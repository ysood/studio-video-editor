import type { SceneNode } from "../bindings/SceneNode";
import { Checkbox, ColorInput, EmptyState, Field, IconButton, Note, Param, Section, Select } from "../ui";
import { milli, units } from "../transform";
import { rgbToHex, hexToRgb } from "./color";
import { addKey, editNodes, removeKey, writeTransform } from "./dispatch";
import { hasKeyAt } from "./edits";
import { transformAt } from "./keyframes";
import { nodeById, setColor, setKind, setVisible } from "./outline";
import { useSession } from "./session";
import { VectorField } from "./VectorField";
import { LIMITS } from "./validate";

/** Far enough that no scene needs more, and well inside the document's own limit. */
const REACH = 1_000_000;
/** A scale has no size at zero, so the field's floor is a thousandth. */
const MIN_SCALE = 0.001;

/**
 * The selected node's properties, built the way the clip's Transform panel is: sections
 * of labelled fields, numbers that scrub, a keyframe diamond at the end of the heading.
 */
export function ObjectPanel() {
  const { open, selectedId } = useSession();
  const node = nodeById(open.scene.nodes, selectedId);
  if (!node) return <EmptyState>Select a node in the outliner or the viewport to change it.</EmptyState>;
  // Keyed by the node, so a field's half-typed text does not follow the selection.
  return (
    <div key={node.id}>
      <TransformSection node={node} />
      <AppearanceSection node={node} />
      <KindSection node={node} />
    </div>
  );
}

function TransformSection({ node }: { node: SceneNode }) {
  const { open, frame, locked } = useSession();
  const t = transformAt(node, frame);
  const animated = node.keyframes.length > 0;
  const onKey = hasKeyAt(node, frame);
  const write = (next: typeof t) => void writeTransform(open.scene.id, node.id, frame, next);
  return (
    <Section
      title="Transform"
      action={
        <IconButton
          size="small"
          icon={onKey ? "keyframeOn" : "keyframe"}
          label={onKey ? "Remove the key at this frame" : "Key this node at this frame"}
          pressed={onKey}
          disabled={locked}
          onClick={() =>
            void (onKey ? removeKey(open.scene.id, node.id, frame) : addKey(open.scene.id, node.id, frame))
          }
        />
      }
    >
      <VectorField
        label="Position"
        value={t.position}
        min={-REACH}
        max={REACH}
        step={0.01}
        disabled={locked}
        onCommit={(position) => write({ ...t, position })}
      />
      <VectorField
        label="Rotation"
        value={t.rotation}
        min={-3600}
        max={3600}
        step={0.5}
        disabled={locked}
        onCommit={(rotation) => write({ ...t, rotation })}
      />
      <VectorField
        label="Scale"
        value={t.scale}
        min={MIN_SCALE}
        max={1000}
        step={0.01}
        disabled={locked}
        onCommit={(scale) => write({ ...t, scale })}
      />
      {/* The one rule, said where it applies. */}
      <Note>
        {animated
          ? "Animated: a change here is keyed at this frame."
          : "Not animated: a change here moves the node. Key it to animate it."}
      </Note>
    </Section>
  );
}

function AppearanceSection({ node }: { node: SceneNode }) {
  const { open, locked } = useSession();
  // Cameras and empties are not drawn, so a colour would mean nothing on them.
  const drawn = node.kind.type !== "camera" && node.kind.type !== "empty";
  return (
    <Section title="Appearance">
      {drawn && (
        <Field label="Color">
          <ColorInput
            value={rgbToHex(node.color)}
            disabled={locked}
            ariaLabel="Color"
            onChange={(hex) => {
              const color = hexToRgb(hex);
              if (color) void editNodes(open.scene.id, (nodes) => setColor(nodes, node.id, color));
            }}
          />
        </Field>
      )}
      <Field label="Visible">
        <Checkbox
          checked={node.visible}
          disabled={locked}
          ariaLabel="Visible"
          onChange={(visible) => void editNodes(open.scene.id, (nodes) => setVisible(nodes, node.id, visible))}
        />
      </Field>
    </Section>
  );
}

const LIGHTS = [
  { value: "sun", label: "Sun" },
  { value: "point", label: "Point" },
];

/** What only a camera or a light has: a field of view, or a kind and a strength. */
function KindSection({ node }: { node: SceneNode }) {
  const { open, locked } = useSession();
  const { kind } = node;
  const change = (next: SceneNode["kind"]) => void editNodes(open.scene.id, (nodes) => setKind(nodes, node.id, next));
  if (kind.type === "camera") {
    return (
      <Section title="Camera">
        <Param
          label="Field of view"
          unit="°"
          value={units(kind.fov)}
          min={units(LIMITS.minFov)}
          max={units(LIMITS.maxFov)}
          step={1}
          precision={1}
          resetTo={50}
          disabled={locked}
          onCommit={(degrees) => change({ type: "camera", fov: milli(degrees) })}
        />
      </Section>
    );
  }
  if (kind.type === "light") {
    return (
      <Section title="Light">
        <Field label="Type">
          <Select
            value={kind.light}
            options={LIGHTS}
            disabled={locked}
            ariaLabel="Light type"
            onChange={(light) => change({ ...kind, light: light === "point" ? "point" : "sun" })}
          />
        </Field>
        <Param
          label="Intensity"
          value={units(kind.intensity)}
          min={0}
          max={units(LIMITS.maxIntensity)}
          sliderMax={10}
          step={0.1}
          precision={2}
          resetTo={3}
          disabled={locked}
          onCommit={(intensity) => change({ ...kind, intensity: milli(intensity) })}
        />
      </Section>
    );
  }
  return null;
}
