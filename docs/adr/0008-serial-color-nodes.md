# Serial color nodes

Color is a workspace for grading one shot at a time. The bottom switch opens
a viewer and node inspector above a chronological shot strip and a serial node editor.
Selecting a shot selects its clip and seeks the viewer. Selecting a node changes the
inspector. Selection and gestures belong to the UI.

The clip owns an ordered list of nodes. Its order is the signal path, so connections
have no separately editable or persisted state. A node has an ID local to the clip,
a name, an enabled flag and one operation: correction, three tonal color wheels, master and RGB
curves, or a file LUT. A neutral or bypassed node is still an editable step. The core accepts the
whole list as one validated, undoable change. A caller editing a previously read
chain can supply the expected chain to reject stale writes. Whole-chain replacement
also supports copying a grade between shots.

Existing clip effects and animated color remain the input to the new chain. This keeps
old projects and the meaning of existing agent tools intact. The chain runs before
keying, masks and lettering. Paused native preview and export share the renderer.
The browser viewer approximates primary correction. The native player shows the source
during playback and the rendered grade when paused. Before grade skips the selected
clip’s nodes in a temporary render copy so comparing pictures creates no undo entry.

Use the existing workspace switch, viewer and field primitives. Show a channel's
tone response on an editable graph and keep numerical entry for precision and keyboard
use. Keep the graph linear with explicit move commands. No freeform graph library
is needed for a chain.
