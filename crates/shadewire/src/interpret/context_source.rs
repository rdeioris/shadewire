use crate::{ContextRead, Space, TransformKind, Type, Value};

/// Supplies everything the host provides to a shader: geometry, frame and light data.
pub trait ContextSource {
    fn read(&mut self, read: &ContextRead) -> Value;
    fn transform(&mut self, kind: TransformKind, from: Space, to: Space, v: [f32; 3]) -> [f32; 3];

    /// Argument `index` of a function's call (`NodeKind::Param`), of type `ty`; zero unless the source says.
    fn param(&mut self, index: usize, ty: Type) -> Value {
        let _ = index;
        Value::zero(ty)
    }
}
