//! Sekisho's A2A rules, with no IO: which requests an agent may get (D247,
//! D248), the task and context IDs a request or an answer names (D290), and
//! the card Sekisho serves for an agent (D265).

pub mod card;
pub mod client;
pub mod rules;

pub use card::{Interface, NoInterface, interface, served_card};
pub use rules::{
    A2aCall, A2aRefusal, A2aVersion, TaskIds, TooManyIds, answer_ids, check, named_ids,
};
