//! The smallest effect graph, implemented in Rust: `IGraphicsEffect` + `IGraphicsEffectSource` +
//! `IGraphicsEffectD2D1Interop` on one object, which is all Windows.UI.Composition asks of an
//! effect (the "Win2D-style" description of docs/shell-design.md 5.2, without Win2D).
//!
//! One generic node: a D2D1 effect CLSID, its properties as `IPropertyValue`s in index order, its
//! sources. A graph is nodes pointing at each other and at `CompositionEffectSourceParameter`s.

use std::cell::RefCell;

use windows::{
    core::{implement, Error, Interface, Result, GUID, HSTRING, PCWSTR},
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
    },
    UI::Composition::{CompositionEffectBrush, CompositionEffectSourceParameter, Compositor},
    Win32::{
        Foundation::E_INVALIDARG,
        System::WinRT::Graphics::Direct2D::{
            IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
            GRAPHICS_EFFECT_PROPERTY_MAPPING,
        },
    },
};

/// `CLSID_D2D1GaussianBlur`: properties STANDARD_DEVIATION (f32), OPTIMIZATION (u32), BORDER_MODE (u32).
pub const CLSID_GAUSSIAN_BLUR: GUID = GUID::from_u128(0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5);
/// `CLSID_D2D1ColorMatrix`: properties COLOR_MATRIX (f32[20], 5x4), ALPHA_MODE (u32), CLAMP_OUTPUT (bool).
pub const CLSID_COLOR_MATRIX: GUID = GUID::from_u128(0x921f03d6_641c_47df_852d_b4bb6153ae11);
/// `D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED`.
const COLORMATRIX_ALPHA_PREMULTIPLIED: u32 = 1;

/// One effect node. Built by [`Node::new`]; handed to the compositor as an `IGraphicsEffect`.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
pub struct Node {
    clsid: GUID,
    name: RefCell<HSTRING>,
    props: Vec<IPropertyValue>,
    sources: Vec<IGraphicsEffectSource>,
}

/// A property value, as the composition engine reads it.
pub enum Prop {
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

impl Node {
    /// A node of the D2D1 effect `clsid`.
    pub fn effect(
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

/// `D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY` is 2, `BALANCED` 1, `SPEED` 0.
const BLUR_BALANCED: u32 = 1;
/// `D2D1_BORDER_MODE_HARD`: no soft fade at the edge of the backdrop.
const BORDER_HARD: u32 = 1;

/// `Gaussian blur(sigma px)` of the source parameter named `source`.
pub fn blur_graph(source: &str, sigma_px: f32) -> Result<IGraphicsEffect> {
    let parameter = CompositionEffectSourceParameter::Create(&HSTRING::from(source))?;
    Node::effect(
        CLSID_GAUSSIAN_BLUR,
        "blur",
        &[
            Prop::F32(sigma_px),
            Prop::U32(BLUR_BALANCED),
            Prop::U32(BORDER_HARD),
        ],
        vec![parameter.cast()?],
    )
}

/// The veil of the look doc, `(1 - a) * B + a * slope * luma(B) + a * base`, as one colour matrix
/// over a Gaussian blur of the source parameter. (An arithmetic composite needs the blur twice, and
/// composition refuses a graph in which one node has two parents: "Non-tree shaped effect graph".)
/// Rows of the matrix are the input channels r, g, b, a; the fifth row is the offset.
pub fn blur_veil_graph(source: &str, sigma_px: f32, a: f32, slope: f32, base: f32) -> Result<IGraphicsEffect> {
    let blur = blur_graph(source, sigma_px)?;
    let luma = [0.2126f32, 0.7152, 0.0722];
    let mut m = [0.0f32; 20];
    for r in 0..3 {
        for c in 0..3 {
            m[r * 4 + c] = a * slope * luma[r] + if r == c { 1.0 - a } else { 0.0 };
        }
    }
    m[3 * 4 + 3] = 1.0; // alpha passes through
    for c in 0..3 {
        m[4 * 4 + c] = a * base;
    }
    Node::effect(
        CLSID_COLOR_MATRIX,
        "veil",
        &[
            Prop::F32x20(m),
            Prop::U32(COLORMATRIX_ALPHA_PREMULTIPLIED),
            Prop::Bool(true),
        ],
        vec![blur.cast()?],
    )
}

/// An effect brush of `graph` whose source parameter `source` is `backdrop`.
pub fn effect_brush(
    compositor: &Compositor,
    graph: &IGraphicsEffect,
    source: &str,
    backdrop: &windows::UI::Composition::CompositionBrush,
) -> Result<CompositionEffectBrush> {
    let factory = compositor.CreateEffectFactory(graph)?;
    let brush = factory.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from(source), backdrop)?;
    Ok(brush)
}
