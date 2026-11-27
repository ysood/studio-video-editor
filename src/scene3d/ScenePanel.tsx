import { ColorInput, Field, Note, Section, Switch } from "../ui";
import { hexToRgb, rgbToHex } from "./color";
import { DEFAULT_BACKGROUND } from "./defaults";
import { editScene } from "./dispatch";
import type { Rgb } from "../bindings/Rgb";
import { useSession } from "./session";

/**
 * What belongs to the layer as a whole and to no node of it. For now that is the
 * background: off, the layer is drawn over nothing and the timeline shows through it;
 * on, it is a colour and the layer covers what is under it.
 */
export function ScenePanel() {
  const { open, locked } = useSession();
  const { scene } = open;
  const set = (color: Rgb | null) =>
    void editScene(scene.id, (current) => ({ type: "SetSceneBackground", sceneId: current.id, color }));
  return (
    <Section
      title="Background"
      lead={
        <Switch
          checked={scene.background !== null}
          disabled={locked}
          ariaLabel="Draw a background"
          onChange={(on) => set(on ? DEFAULT_BACKGROUND : null)}
        />
      }
    >
      {scene.background && (
        <Field label="Color">
          <ColorInput
            value={rgbToHex(scene.background)}
            disabled={locked}
            ariaLabel="Background color"
            onChange={(hex) => {
              const color = hexToRgb(hex);
              if (color) set(color);
            }}
          />
        </Field>
      )}
      <Note>
        {scene.background
          ? "The layer covers what is under it on the timeline."
          : "Transparent: what is under the layer on the timeline shows through."}
      </Note>
    </Section>
  );
}
