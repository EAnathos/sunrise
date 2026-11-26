//! Which peer runs a block-contact callback.

/// The peer a block-contact callback runs on. The callback determines which edits it accepts.
// exhaustive: a contact runs on the server or on a predicting client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
pub enum ContactSide {
    /// The authoritative server.
    Server,
    /// A client running local movement prediction.
    Predicting,
}
