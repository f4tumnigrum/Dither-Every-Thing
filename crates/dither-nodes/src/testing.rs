//! Helpers for testing nodes outside a graph.

use std::sync::Arc;

use dither_base::{CancelToken, Plane};
use dither_graph::{Assets, EvalCx, NoAssets, NodeError, Params, Registry, Value};
use serde_json::Value as Json;

use crate::common::image_of;

/// Runs the latest version of `kind` on `inputs` with its defaults overridden by `params`, each
/// checked as evaluation would. The composition size is the first image input's, else 64×64.
pub fn run(
    registry: &Registry,
    kind: &str,
    params: &[(&str, Json)],
    inputs: &[Option<Value>],
) -> Result<Vec<Value>, NodeError> {
    run_with(registry, kind, params, inputs, &NoAssets)
}

/// [`run`] with assets.
pub fn run_with(
    registry: &Registry,
    kind: &str,
    params: &[(&str, Json)],
    inputs: &[Option<Value>],
    assets: &dyn Assets,
) -> Result<Vec<Value>, NodeError> {
    let def = registry.latest(kind).unwrap_or_else(|| panic!("no node {kind}"));
    let meta = def.meta();
    let mut values = meta.defaults(&[]).values().clone();
    for (id, value) in params {
        let spec = meta
            .param_spec(id)
            .unwrap_or_else(|| panic!("{kind} has no parameter {id}"));
        let checked = spec.check(value).map_err(|e| NodeError::failed(format!("{id}: {e}")))?;
        values.insert((*id).into(), checked);
    }
    let cancel = CancelToken::new();
    let mut cx = EvalCx::standalone(&cancel, assets);
    cx.comp_size = inputs.iter().flatten().find_map(Value::size).unwrap_or((64, 64));
    def.eval(&mut cx, inputs, &Params::new(values))
}

/// A gray ramp from black on the left to white on the right, in linear light.
pub fn ramp(width: u32, height: u32) -> Value {
    let plane = Plane::from_fn(width, height, |x, _| {
        dither_color::transfer::srgb_to_linear(x as f32 / (width.max(2) - 1) as f32)
    });
    Value::Image(Arc::new(image_of(vec![plane], None).expect("one plane")))
}

/// Hues across, light to dark down, in linear light.
pub fn chart(width: u32, height: u32) -> Value {
    let planes = [0.0f32, 1.0 / 3.0, 2.0 / 3.0].map(|phase| {
        Plane::from_fn(width, height, |x, y| {
            let hue = x as f32 / width as f32;
            let light = 1.0 - y as f32 / height as f32;
            let wave = 0.5 + 0.5 * libm::cosf(std::f32::consts::TAU * (hue - phase));
            dither_color::transfer::srgb_to_linear((wave * light).clamp(0.0, 1.0))
        })
    });
    Value::Image(Arc::new(image_of(planes.to_vec(), None).expect("three planes")))
}

/// The palette indices of an indexed result.
pub fn indices(value: &Value) -> &Plane<u8> {
    match value {
        Value::Indexed { image, .. } => image.indices(),
        other => panic!("not indexed: {:?}", other.port_type()),
    }
}
