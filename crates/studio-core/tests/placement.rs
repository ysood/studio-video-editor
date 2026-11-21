//! The compositing convention as numbers, so the three languages that implement it
//! cannot drift apart quietly.
//!
//! `studio-core` decides where a clip's picture goes. The native preview asks it, the
//! render graph asks it, and the window's handles cannot: they are drawn in the webview
//! from `src/viewer/framing.ts`, which has to say the same thing in TypeScript. Types
//! are held together by `npm run check:bindings`; arithmetic is not held together by
//! anything a compiler can see.
//!
//! So the convention is written down once, here, as a table of cases and the answers
//! the core gives for them. This test writes the table and checks it. The TypeScript
//! side reads the same file in `src/viewer/placement.test.ts`. A change to the
//! convention fails on both sides, and a change made on purpose is one regenerated
//! file that shows in review exactly which numbers moved.
//!
//! To regenerate: `STUDIO_UPDATE_SNAPSHOT=1 cargo test -p studio-core --test placement`.

use serde_json::{json, Value};
use studio_core::compositing::{Placement, Size};
use studio_core::model::{Offset, Scale, Transform};
use studio_core::units::MILLI;

/// Six decimals: far finer than a pixel, and coarse enough that the last bit of a
/// float does not decide whether the suite passes.
fn round(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

struct Case {
    /// What the case is for, so a failure says which rule broke.
    name: &'static str,
    transform: Transform,
    source: (u32, u32),
    canvas: (u32, u32),
}

fn cases() -> Vec<Case> {
    let hd = (1920, 1080);
    let at = |x: i32, y: i32| Offset {
        x: x * MILLI,
        y: y * MILLI,
    };
    let by = |x: i32, y: i32| Scale {
        x: x * MILLI / 100,
        y: y * MILLI / 100,
    };
    vec![
        Case {
            name: "nothing done to the clip",
            transform: Transform::IDENTITY,
            source: hd,
            canvas: hd,
        },
        Case {
            name: "a portrait source letterboxed into a landscape frame",
            transform: Transform::IDENTITY,
            source: (1080, 1920),
            canvas: hd,
        },
        Case {
            name: "position alone",
            transform: Transform {
                position: at(120, -80),
                ..Transform::IDENTITY
            },
            source: hd,
            canvas: hd,
        },
        Case {
            name: "scale about the centre",
            transform: Transform {
                scale: by(50, 50),
                ..Transform::IDENTITY
            },
            source: hd,
            canvas: hd,
        },
        Case {
            name: "scale about an anchor off the centre",
            transform: Transform {
                anchor: at(-480, 270),
                scale: by(200, 200),
                ..Transform::IDENTITY
            },
            source: hd,
            canvas: hd,
        },
        Case {
            name: "a quarter turn clockwise",
            transform: Transform {
                rotation: 90 * MILLI,
                ..Transform::IDENTITY
            },
            source: hd,
            canvas: hd,
        },
        Case {
            name: "a turn the other way, off the centre",
            transform: Transform {
                anchor: at(200, 0),
                rotation: -30 * MILLI,
                ..Transform::IDENTITY
            },
            source: hd,
            canvas: hd,
        },
        Case {
            name: "all of it at once, on a square frame",
            transform: Transform {
                position: at(-60, 25),
                anchor: at(90, -45),
                scale: by(140, 70),
                rotation: 15 * MILLI,
                opacity: MILLI / 2,
            },
            source: (1280, 720),
            canvas: (1080, 1080),
        },
        Case {
            name: "a scale that is not square",
            transform: Transform {
                scale: by(200, 50),
                ..Transform::IDENTITY
            },
            source: hd,
            canvas: hd,
        },
    ]
}

fn table() -> Value {
    let answers: Vec<Value> = cases()
        .into_iter()
        .map(|case| {
            let canvas = Size::of(case.canvas.0, case.canvas.1);
            let placed = Placement::of(case.transform, canvas);
            let (dx, dy) = placed.centre_offset();
            let quad: Vec<Value> = placed
                .quad(Size::of(case.source.0, case.source.1))
                .iter()
                .map(|p| json!({ "x": round(p.x), "y": round(p.y) }))
                .collect();
            json!({
                "name": case.name,
                "transform": case.transform,
                "source": { "width": case.source.0, "height": case.source.1 },
                "canvas": { "width": case.canvas.0, "height": case.canvas.1 },
                "centreOffset": { "x": round(dx), "y": round(dy) },
                "quad": quad,
            })
        })
        .collect();
    json!({
        "note": "Generated by crates/studio-core/tests/placement.rs. The quad is the \
                 picture's corners in frame pixels, clockwise from the top left.",
        "cases": answers,
    })
}

#[test]
fn the_compositing_convention_only_changes_on_purpose() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/placement.json");
    let now = table();
    if std::env::var_os("STUDIO_UPDATE_SNAPSHOT").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
        return;
    }
    let kept: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| {
            panic!(
                "no table at {}; run once with STUDIO_UPDATE_SNAPSHOT=1",
                path.display()
            )
        });
    assert_eq!(
        kept, now,
        "where a clip's picture lands has changed. If that was the intention, \
         regenerate with STUDIO_UPDATE_SNAPSHOT=1 and check that \
         src/viewer/framing.ts still agrees."
    );
}
