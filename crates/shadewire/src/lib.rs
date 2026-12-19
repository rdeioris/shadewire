//! Shadewire core: the material IR (a typed DAG), optimizer, CPU interpreter and reflection
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/rdeioris/shadewire/main/assets/logo/shadewire-mark.svg",
    html_favicon_url = "https://raw.githubusercontent.com/rdeioris/shadewire/main/assets/logo/png/shadewire-mark-64.png"
)]

pub mod classify;
mod closure;
pub mod compound;
mod context;
pub mod dag;
mod dump;
mod error;
pub mod export;
pub mod interpret;
mod node;
mod op;
pub mod opacity;
pub mod ops;
pub mod optimize;
pub mod reflection;
pub mod shader;
mod space;
mod structure_hash;
pub mod stub;
mod surface;
#[cfg(test)]
mod function_tests;
mod table;
#[cfg(feature = "test-support")]
pub mod testing;
mod texture;
mod types;
mod ui;
mod value;
mod value_parse;

pub use classify::ParamKind;
pub use closure::{ClosureGraph, ClosureId, ClosureNode, ClosureType};
pub use compound::Compound;
pub use context::{ContextClass, ContextRead, HOST_PREFIX};
pub use dag::Dag;
pub use error::{Error, Location};
pub use node::{Node, NodeId, NodeKind};
pub use op::{Op, TransformKind, transform_name};
pub use ops::{eval_op, input_names, op_for_category};
pub use reflection::{BindingOptions, ContextEntry, FieldDepends, Reflection, SourceInfo, reflect};
pub use space::Space;
pub use structure_hash::structure_hash;
pub use stub::{FN_PREFIX, FUNCTION_MODEL, STUB_PREFIX, StubCode, StubDecl};
pub use surface::{LOBE_MODELS, Surface, SurfaceField, model_struct_name};
pub use table::Table;
pub use texture::{AddressMode, FilterMode, TextureDesc};
pub use types::Type;
pub use ui::UiHints;
pub use value::Value;
pub use value_parse::ParseValueError;
