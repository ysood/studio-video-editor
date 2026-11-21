//! Who the assistant talks to.
//!
//! One provider, on purpose (ADR-0009): a person signs in with their own ChatGPT plan
//! rather than pasting an API key, which is a sign-in flow and a token shape that are
//! that provider's and nobody else's. A trait with one implementation would be a guess
//! at what the second one needs, and the guess is usually wrong in the places that
//! matter: the scopes, the refusal codes, the shape of a tool call.
//!
//! What this module is instead is the answer to "where would a second one start". Every
//! fact about the provider that is a name, an address or a word in a protocol is here,
//! so the parts that are shaped like it, the request mapping in `client` and the tool
//! call shape in `turn`, are the only places left to read.

/// The provider's identity. Every endpoint discovered at sign-in has to be on this
/// origin, which is what stops a tampered discovery document sending the tokens
/// somewhere else.
pub const ISSUER: &str = "https://auth.openai.com";

/// What the tokens are for. Sent on every authorize, exchange and refresh, because the
/// grant is scoped to it.
pub const RESOURCE: &str = "https://api.openai.com/v1";

/// Where the requests go. The same origin as `RESOURCE`, and separate from it because
/// one is a grant and the other is an address.
pub const API: &str = "https://api.openai.com/v1";

/// The name a person will see in their ChatGPT settings, where they can revoke this.
pub const AGENT_NAME: &str = "Studio";

/// The client id used only until a real one is issued. Never stored, never exchanged.
pub const FIRST_SIGN_IN: &str = "dynamic_agent_client";

/// Sign-in is through a person's own ChatGPT plan rather than an API key, so the scopes
/// are the two halves of that: who you are, and permission to spend your plan.
///
/// `offline_access` is what makes a refresh token possible, which is what makes signing
/// in once rather than every launch possible.
pub const SCOPES: &[&str] = &[
    "openid",
    "profile",
    "email",
    "offline_access",
    "resource.invoke",
    SCOPE_INFERENCE,
];

/// The scope that actually permits inference against the plan.
///
/// Named on its own because it is the one that can be withheld while sign-in still
/// succeeds, and that case needs saying differently from being signed out.
pub const SCOPE_INFERENCE: &str = "chatgpt.tokens.use.direct";
