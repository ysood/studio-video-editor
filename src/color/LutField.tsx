import { useCallback, useEffect, useState } from "react";
import type { Lut } from "../bindings/Lut";
import { ipc } from "../ipc";
import { fail } from "../store";
import { Field, IconButton, Note, Select, Tooltip } from "../ui";

/**
 * Choosing a lookup table.
 *
 * A LUT is a file, and picking one from disk every time is right for a LUT somebody
 * has just sent you and wrong for the handful you always reach for. The ones in the
 * installation's own folder are listed here, and the file picker is the last entry
 * rather than the only way in. A file picked from anywhere else is still just a path,
 * so nothing about the document changes: this is where a person finds a LUT.
 *
 * The list is read when the field appears, so a LUT dropped into the folder while the
 * app is running is there as soon as you come back to a LUT node.
 */

/** The value that stands for "not one of these": the picker, kept last. */
const CHOOSE = "\u0000choose";

export function LutField({
  path,
  disabled,
  onPick,
  onChoose,
}: {
  /** The file the node is using now, if it has one. */
  path?: string;
  disabled?: boolean;
  /** Use this file from the library. */
  onPick: (path: string) => void;
  /** Open the file picker. */
  onChoose: () => void;
}) {
  const [library, setLibrary] = useState<Lut[] | null>(null);
  const [folder, setFolder] = useState<string | null>(null);

  const load = useCallback(() => {
    ipc
      .lutLibrary()
      .then(setLibrary)
      .catch((error) => {
        // A library that cannot be read is an empty one: the picker still works, which
        // is what this field did before there was a library at all.
        setLibrary([]);
        fail(error);
      });
    ipc.lutFolder().then(setFolder).catch(() => setFolder(null));
  }, []);
  useEffect(load, [load]);

  const installed = library ?? [];
  const known = installed.some((lut) => lut.path === path);
  const name = (p: string) => p.split("/").pop() ?? p;
  const options = [
    // A file from somewhere else is shown as it is, so the field always says what the
    // node is actually using.
    ...(path && !known ? [{ value: path, label: name(path) }] : []),
    ...installed.map((lut) => ({
      value: lut.path,
      label: lut.bundled ? `${lut.name} (built in)` : lut.name,
    })),
    { value: CHOOSE, label: "Choose file…" },
  ];

  return (
    <>
      <Field label="LUT file">
        {/* The field gives its control one cell, so the picker and the way to the
            folder share it rather than the button dropping to a line of its own. */}
        <span className="flex min-w-0 items-center gap-3">
          <span className="min-w-0 flex-1">
            <Select
              ariaLabel="Lookup table"
              disabled={disabled}
              value={path ?? ""}
              options={options}
              onChange={(value) => (value === CHOOSE ? onChoose() : onPick(value))}
            />
          </span>
          <Tooltip label="Open the LUT folder">
            <IconButton
              icon="folder"
              label="Open the LUT folder"
              onClick={() => {
                void ipc.lutReveal();
                // It is being opened so that something can be put in it; look again
                // when the window comes back.
                setTimeout(load, 1500);
              }}
            />
          </Tooltip>
        </span>
      </Field>
      {library !== null && installed.length === 0 && (
        <Note>
          {folder
            ? `Put .cube or .3dl files in ${folder} to keep them here.`
            : "Pick a file, or keep LUTs in the app's own folder to list them here."}
        </Note>
      )}
    </>
  );
}
