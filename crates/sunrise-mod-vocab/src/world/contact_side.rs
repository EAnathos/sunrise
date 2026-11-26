//! Which peer runs a block-contact callback.

/// The peer a block-contact callback runs on.
///
/// The server simulates every body. A client simulates only the body it moves itself (the
/// window's player and a vehicle it drives), and a callback it runs there may change movement
/// only; the server applies everything else.
// exhaustive: a contact runs on the server or on a predicting client, and a match decides what it may write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
pub enum ContactSide {
    /// The server, which applies every write.
    Server,
    /// A client moving its own player or the vehicle it drives, replayed ticks included.
    Predicting,
}
