"""Numerical contracts for the pinned managed renderer. Run with the color venv."""

import sys
import unittest
from pathlib import Path

sys.path.insert(
    0,
    str(Path(__file__).resolve().parents[2] / "crates/studio-core/src/export/managed"),
)
import numpy as np
from processor import convert, display_transform, grade, lut_domain


def node(**op):
    return {"enabled": True, "operation": op}


def corrector(**changes):
    op = dict(
        type="serial",
        exposure=0,
        warmth=0,
        tint=0,
        pivot=414,
        grade=dict(contrast=1000, brightness=0, saturation=1000, gamma=1000),
        wheels=[dict(strength=0, hue=0)] * 4,
        curves=[[dict(x=0, y=0), dict(x=1000, y=1000)]] * 4,
    )
    return node(**(op | changes))


class ColorPipeline(unittest.TestCase):
    def test_sony_middle_gray_and_black(self):
        # Sony's published full-range 10-bit S-Log3 formula.
        for profile in ("sonySLog3SGamut3", "sonySLog3SGamut3Cine"):
            encoded = np.repeat(
                np.array([95, 420], dtype=np.float32)[:, None] / 1023, 3, axis=1
            )
            scene = lut_domain(encoded, profile, True)
            np.testing.assert_allclose(scene[0], 0, atol=0.00003)
            np.testing.assert_allclose(scene[1], 0.18, atol=0.00003)

    def test_davinci_intermediate_reference(self):
        # DaVinci Wide Gamut Intermediate v1.1, Blackmagic's published OETF.
        neutral = np.array([0.0, 0.001, 0.18, 1.0, 4.0], dtype=np.float32)
        rgb = np.repeat(neutral[:, None], 3, axis=1)
        actual = lut_domain(rgb.copy(), "daVinciIntermediate", False)
        expected = np.where(
            neutral < 0.00262409,
            neutral * 10.44426855,
            (np.log2(neutral + 0.0075) + 7) * 0.07329248,
        )
        np.testing.assert_allclose(actual[:, 1], expected, atol=0.00001)
        np.testing.assert_allclose(
            lut_domain(actual, "daVinciIntermediate", True), rgb, atol=0.0001
        )

    def test_aces_sdr_middle_gray(self):
        # ACES 2 SDR renders 18% scene grey to 10 cd/m² on a 100 cd/m² display.
        grey = np.full((1, 3), 0.18, dtype=np.float32)
        signal = convert(grey, display_transform())
        np.testing.assert_allclose(100 * signal**2.4, 10, atol=0.02)

    def test_finished_sdr_keeps_every_legal_code(self):
        codes = np.arange(64, 941)
        normalized = np.repeat(((codes - 64) / 876)[:, None], 3, axis=1).astype(
            np.float32
        )
        scene = lut_domain(normalized.copy(), "finishedRec709", True)
        out = lut_domain(scene, "finishedRec709", False)
        np.testing.assert_equal(np.rint(out[:, 1] * 876 + 64), codes)

    def test_boundaries_do_not_double_render(self):
        scene = np.array([[0.18, 0.18, 0.18], [4.0, 1.0, -0.02]], dtype=np.float32)
        steps = [
            node(type="conversion", input=None, output="acesCct"),
            corrector(exposure=1000),
            node(type="conversion", input=None, output="finishedRec709"),
        ]
        np.testing.assert_array_equal(
            grade(scene.copy(), steps, "sonySLog3SGamut3Cine"), 2 * scene
        )

    def test_corrector_respects_the_incoming_encoding(self):
        scene = np.full((2, 2, 3), 0.18, dtype=np.float32)
        curve = [dict(x=0, y=0), dict(x=500, y=700), dict(x=1000, y=1000)]
        op = corrector(curves=[curve] * 4)

        def result(space):
            return grade(
                scene.copy(), [node(type="conversion", input=None, output=space), op]
            )

        self.assertGreater(
            float(np.max(abs(result("acesCct") - result("acesCg")))), 0.02
        )
        op["enabled"] = False
        np.testing.assert_array_equal(result("acesCct"), scene)


if __name__ == "__main__":
    unittest.main()
