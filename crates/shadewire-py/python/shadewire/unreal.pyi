"""The Unreal material graph front end (the Rust crate `shadewire_unreal`)."""

from typing import List, Optional, Sequence, Tuple

from . import Ir

def to_ir(
    text: str,
    material: Optional[str] = None,
    models: Optional[Sequence[str]] = None,
    working_colorspace: Optional[str] = None,
    values_as_uniforms: bool = True,
    writes: Optional[Sequence[Tuple[str, str]]] = None,
    landscape: Optional[Tuple[Tuple[float, float, float], Tuple[float, float]]] = None,
) -> Ir:
    """`writes`: the `(asset, material_type)` runtime virtual textures the primitives draw the material into,
    one function each in `Ir.functions`; `landscape`: `((x, y, z), (quad_x, quad_y))` in centimetres, for a
    landscape material's texture coordinate 0 in them."""
    ...
def material_names(text: str) -> List[str]: ...
