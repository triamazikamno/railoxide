//! Typed decoding and compiled ERC-7730 display plans for `RailOxide`.

mod decode;
pub use decode::{MAX_CALLDATA_BYTES, Value, decode};
pub mod plan;

mod evaluate;
pub mod format;
pub use evaluate::{
    Asset, Call, Description, Failure, Field, Operation, TextBudget, evaluate, evaluate_typed,
    evaluate_typed_plan, registry, typed_registry,
};
