# ADR-0010: The window serves the project it has open

## Context

Studio's tool catalogue has two carriers. Inside the app, the assistant pane and the
settings call `agent::run` in process. Outside it, `studio-mcp` opens a project file and
answers the Model Context Protocol on stdin and stdout, for a client in another process
such as Claude Code or Codex.

A project file has one owner. Both carriers keep a whole document in memory and save it
whole, so two of them on one file would each overwrite the other's work, and
`ProjectLock` has always stopped that: the app claims a project when it opens one, and
`studio-mcp` claimed one for as long as it ran.

The result was that the two carriers excluded each other. Opening a timeline to look at
it meant stopping the client. Running a client meant working blind, or closing the
window first and reopening it afterwards to see what had happened. Neither is what a
person wants while they are working, and the second is worst exactly when it matters
most: while writing the prompts and skills that drive the tools, which is when you need
to see what a call did.

The temptation is to call this a mode and give it a flag. Headless or attached, pick
one when you start. That is the wrong shape, because the person switches by opening a
window, not by restarting a client.

## Decision

Whoever holds the project serves it, decided per call.

- The app listens on a socket in its own config folder, mode 0600, and answers the
  protocol there. A call that arrives runs `agent::run`, the path the pane already runs,
  so an edit from outside is checked the same way, lands on the same undo stack, and
  reaches the window the same way an edit from a menu does.
- The claim a holder leaves beside the project carries the holder's address when it has
  one. A client refused the file reads from the refusal where to go instead.
- `studio-mcp` takes the claim for the length of a call rather than the length of the
  process. With the claim free between calls, opening the project in the app is all a
  person has to do: the window takes the claim, and the client's next call finds it
  held and goes to the socket. Close the window and the next call is served locally
  again.
- A client that reaches the socket greets it with the project it means. Between reading
  a claim and connecting, the person may have closed that project, so a window that has
  moved on says so and the client looks again at who holds the file.

`Surface` keeps two variants rather than gaining a third. Not every tool is safe
everywhere, and what decides it is what the caller is driving: a caller driving the
document on screen, with the person watching and one shared history behind it, may
undo; a caller holding a file of its own may not, because there is no history there to
walk. Those were the same thing while "in the app" meant "in the app's process", and
they came apart here. An attached client is `InApp`, so "undo that" from the client and
the keystroke in the window are one action on one stack.

## Consequences

- Headless stays the default and the priority. It needs no window, works over SSH and
  in CI, and is what a client gets on any project the app does not have open. Attaching
  is what happens when a window is open, not a replacement for it.
- An attached call is saved as soon as it has changed something, which matches the
  headless server. It saves the whole document, so a person's own unsaved edits are
  written too. A project the app has never saved has no path to save to; those calls
  succeed in memory and say they were not saved.
- Letting the claim go between calls means `studio-mcp` is no longer a file's only
  owner. Its copy is reloaded when the file changed while it did not have the claim.
  Nothing is lost by that: the external surface has no undo history, and
  `expectedRevision` already exists so that an edit is never applied to a timeline the
  caller has not seen.
- Cancellation does not reach an attached call. The client's `notifications/cancelled`
  is handled where the conversation is read and is not forwarded, so a long call in the
  window cannot be called off from outside. Everything that runs long in the app is
  started and polled rather than awaited, so this costs nothing today, and forwarding
  it is a small change when it does.
- Progress notices do not reach an attached client either. The app's host reports to
  its own window, and `export.status` is how a client follows a render.
- The socket is Unix only, which matches the app. Elsewhere a client owns the file as
  it did before, and says so if it finds a window it cannot reach.
- Two sockets are not served: a second instance finding one alive leaves it alone, and
  one left behind by a crash is cleared at the next start.
