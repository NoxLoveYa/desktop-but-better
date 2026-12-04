//! The smallest effect graph, implemented in Rust: `IGraphicsEffect` + `IGraphicsEffectSource` +
//! `IGraphicsEffectD2D1Interop` on one object, which is all Windows.UI.Composition asks of an
//! effect (what Win2D's effect classes are, without Win2D).
//!
//! One generic node: a D2D1 effect CLSID, its properties as `IPropertyValue`s in index order, its
//! sources. A graph is a **tree**: every node has one parent (an arithmetic composite that reads
//! one blur twice is "non-tree shaped" and composition refuses it). The graph here is a chain:
//! backdrop parameter, optional Gaussian blur, optional colour matrix.
//!
//! No property is animated, so `GetNamedPropertyMapping` refuses every name. Changing a
//! parameter means building a new brush (`GlassSprite::set_look`), which happens on a setting
//! change, not per frame.

use std::cell::RefCell;

use windows::{
    core::{implement, Error, Interface, Result, GUID, HSTRING, PCWSTR},
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
    },
    Win32::{
        Foundation::E_INVALIDARG,
        System::WinRT::Graphics::Direct2D::{
            IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
            GRAPHICS_EFFECT_PROPERTY_MAPPING,
        },
    },
    UI::Composition::{CompositionBrush, CompositionEffectSourceParameter, Compositor},
};

use super::error::CompError;
use super::look::EffectGraph;

/// `CLSID_D2D1GaussianBlur`: STANDARD_DEVIATION (f32), OPTIMIZATION (u32), BORDER_MODE (u32).
const CLSID_GAUSSIAN_BLUR: GUID = GUID::from_u128(0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5);
/// `CLSID_D2D1ColorMatrix`: COLOR_MATRIX (f32[20], 5x4), ALPHA_MODE (u32), CLAMP_OUTPUT (bool).
const CLSID_COLOR_MATRIX: GUID = GUID::from_u128(0x921f03d6_641c_47df_852d_b4bb6153ae11);
/// `D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED` (quality is 2, speed 0).
const BLUR_BALANCED: u32 = 1;
/// `D2D1_BORDER_MODE_HARD`: no soft fade at the edge of the backdrop.
const BORDER_HARD: u32 = 1;
/// `D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED`.
const ALPHA_PREMULTIPLIED: u32 = 1;
/// Name of the effect source parameter the backdrop brush is bound to.
const SOURCE: &str = "backdrop";

/// A property value, as the composition engine reads it.
enum Prop {
    F32(f32),
    U32(u32),
    Bool(bool),
    F32x20([f32; 20]),
}

impl Prop {
    fn value(&self) -> Result<IPropertyValue> {
        match self {
            Prop::F32(v) => PropertyValue::CreateSingle(*v)?.cast(),
            Prop::U32(v) => PropertyValue::CreateUInt32(*v)?.cast(),
            Prop::Bool(v) => PropertyValue::CreateBoolean(*v)?.cast(),
            Prop::F32x20(v) => PropertyValue::CreateSingleArray(v)?.cast(),
        }
    }
}

/// One effect node, handed to the compositor as an `IGraphicsEffect`.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Node {
    clsid: GUID,
    name: RefCell<HSTRING>,
    props: Vec<IPropertyValue>,
    sources: Vec<IGraphicsEffectSource>,
}

impl Node {
    fn effect(
        clsid: GUID,
        name: &str,
        props: &[Prop],
        sources: Vec<IGraphicsEffectSource>,
    ) -> Result<IGraphicsEffect> {
        let props = props.iter().map(Prop::value).collect::<Result<Vec<_>>>()?;
        let node = Node {
            clsid,
            name: RefCell::new(HSTRING::from(name)),
            props,
            sources,
        };
        Ok(node.into())
    }
}

impl IGraphicsEffectSource_Impl for Node_Impl {}

impl IGraphicsEffect_Impl for Node_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Node_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.clsid)
    }
    // Only animatable properties are looked up by name; this graph has none.
    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        Err(Error::from(E_INVALIDARG))
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        self.props
            .get(index as usize)
            .cloned()
            .ok_or_else(|| Error::from(E_INVALIDARG))
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources
            .get(index as usize)
            .cloned()
            .ok_or_else(|| Error::from(E_INVALIDARG))
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

/// The effect graph for `graph` over the source parameter [`SOURCE`], `None` for a plain graph.
fn build_graph(graph: &EffectGraph) -> Result<Option<IGraphicsEffect>> {
    let mut node: IGraphicsEffectSource =
        CompositionEffectSourceParameter::Create(&HSTRING::from(SOURCE))?.cast()?;
    let mut any = false;
    if let Some(sigma) = graph.blur_sigma_px {
        let blur = Node::effect(
            CLSID_GAUSSIAN_BLUR,
            "blur",
            &[
                Prop::F32(sigma),
                Prop::U32(BLUR_BALANCED),
                Prop::U32(BORDER_HARD),
            ],
            vec![node],
        )?;
        node = blur.cast()?;
        any = true;
    }
    if let Some(matrix) = graph.matrix {
        let veil = Node::effect(
            CLSID_COLOR_MATRIX,
            "veil",
            &[
                Prop::F32x20(matrix),
                Prop::U32(ALPHA_PREMULTIPLIED),
                Prop::Bool(true),
            ],
            vec![node],
        )?;
        node = veil.cast()?;
        any = true;
    }
    if any {
        node.cast().map(Some)
    } else {
        Ok(None)
    }
}

/// The brush for `graph` over `backdrop`: the effect brush, or `backdrop` itself when the graph
/// has no node.
pub(super) fn glass_brush(
    compositor: &Compositor,
    backdrop: &CompositionBrush,
    graph: &EffectGraph,
) -> std::result::Result<CompositionBrush, CompError> {
    let Some(effect) = build_graph(graph).map_err(CompError::at("effect graph"))? else {
        return Ok(backdrop.clone());
    };
    let brush = (|| {
        let factory = compositor.CreateEffectFactory(&effect)?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from(SOURCE), backdrop)?;
        brush.cast::<CompositionBrush>()
    })();
    brush.map_err(CompError::at("effect brush"))
}
