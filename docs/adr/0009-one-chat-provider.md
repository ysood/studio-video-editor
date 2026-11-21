# ADR-0009: One chat provider, and where a second one would start

## Context

The assistant panel talks to one model provider. A person signs in with their own
ChatGPT plan through the system browser, the shell holds the tokens, and the webview
never sees one. Nothing in the panel, the catalogue or the document knows which
provider that is: `studio-agent` is transport free by design, and `agent::run` is the
one path a tool call takes whoever asked for it.

The provider does, though, reach into three places in the shell. Its origin and scopes
are the sign-in. Its Responses API shape is how a turn is sent and read. Its tool call
and tool result shapes are how the catalogue is offered and the answers returned.

A modularity pass over the repository found this and asked the obvious question: should
it be behind a `Provider` trait, as the preview now is behind `Preview` and the host
side of a tool call has always been behind `Host`?

## Decision

One provider, written out plainly, with no trait in front of it.

The two traits that exist were drawn around a line that was already there. `Host` draws
it between deciding what to do, which is pure, and doing it, which touches a disk; that
line is real whether or not a second host ever exists, and `NoHost` uses it. `Preview`
draws it where the platform already divided the code, and a second platform is a stated
goal of ADR-0003.

A `Provider` trait would be drawn around a provider we have not met. The parts that
differ between providers are not the parts a trait of ours would abstract: the scopes
that can be withheld, which refusals are worth retrying, whether a tool call arrives as
one item or two, what a reasoning summary is. A trait written now would fit this
provider's answers to those and be rewritten by the second one, having cost a layer of
indirection in the meantime.

What is done instead is to make the second one cheap to start:

- `chat/provider.rs` holds every fact about the provider that is a name, an address or
  a word in a protocol: the issuer, the resource, the API base, the scopes, the agent
  name. They were spread across three files.
- The parts that are shaped like the provider rather than named after it are
  `chat/client.rs`, which maps a turn onto the Responses API, and `chat/turn.rs`, which
  offers the catalogue and reads calls back. Those two are what a second provider would
  need an implementation of; everything else in `chat/` is sign-in, storage and the
  loop, and is not provider specific.

## Consequences

- A second provider means a trait over `client` and `turn`, and `provider.rs` becoming
  one implementation's constants. That is the work; this ADR exists so it is not
  mistaken for a refactor that should have happened earlier.
- The webview still never sees a token, whatever the provider. That rule is in
  `chat/mod.rs` and is not affected by any of this.
- A reader who wants to know who Studio talks to reads one short module rather than
  grepping for a hostname.
