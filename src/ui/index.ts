// Studio's UI primitives. Panels compose these; they never style raw elements themselves
// for anything these cover. Each primitive reads only theme variables.
//
// Domain free, and checked to be: nothing here may import the generated bindings, the
// stores or the colour module, because a primitive that knows what a clip is stops
// being a primitive. The controls that do know are in `src/controls`.

export { Button, IconButton, PlainButton, type ButtonVariant } from "./Button";
export {
  Checkbox,
  CodeArea,
  ColorInput,
  Composer,
  Field,
  NumberInput,
  Param,
  RadioGroup,
  SearchInput,
  Select,
  Slider,
  Switch,
  TextArea,
  TextInput,
  Value,
  type RadioOption,
  type SelectOption,
} from "./Field";
export { Dialog } from "./Dialog";
export { Icon, iconNames, type IconName } from "./Icon";
export { List, Row, type RowMarker } from "./List";
export {
  Actions,
  EmptyState,
  Gap,
  Note,
  Panel,
  PanelBody,
  PanelToolbar,
  ToolbarRule,
  ProgressBar,
  Section,
  Spacer,
  Well,
} from "./Panel";
export { ContextMenu, Menu, type MenuEntry } from "./Menu";
export { Popover } from "./Popover";
export { Stack } from "./Surface";
export { Segmented, Tabs, type SegmentOption, type TabSpec } from "./Tabs";
export { Tooltip, TooltipProvider } from "./Tooltip";
