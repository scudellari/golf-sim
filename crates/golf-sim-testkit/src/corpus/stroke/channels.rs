//! A scheme swing's delivery from its channels, `stroke/channels`: the meter's delivery output and
//! the would-be shank.

use golf_sim_base::{
    trace::NoProbe,
    variant::{Dict, Variant},
};
use golf_sim_stroke::channels;
use golf_sim_swing::scheme::channels::Channels;

use crate::corpus::read::{self, FieldError};

pub(in crate::corpus) fn run(case: &Dict) -> Result<Variant, String> {
    let args = read::dict_at(case, "input")?;
    let input = read::at(args, "input", |input| {
        super::delivery::delivery_input(read::dict(input)?)
    })?;
    let Some(Variant::PackedFloat64Array(numbers)) = args.get("channels") else {
        return Err(FieldError::new("input.channels", "expected a packed float array").into());
    };
    let &[
        power,
        speed_scale,
        face_deg,
        path_deg,
        loft_deg,
        low_point_m,
        depth_m,
        toe_m,
        up_m,
    ] = numbers.as_slice()
    else {
        return Err("input.channels: expected nine numbers".to_owned());
    };
    let built = channels::build(
        &input,
        &Channels {
            power,
            speed_scale,
            face_deg,
            path_deg,
            loft_deg,
            low_point_m,
            depth_m,
            toe_m,
            up_m,
            faults: Vec::new(),
        },
        // The reference's build_channels leaves the fault to the stroke, which takes it from the
        // checkpoints, so the recorded delivery's fault is that of none.
        &[],
        &mut NoProbe,
    );
    let Variant::Dict(output) = super::delivery::output(&built) else {
        return Err("delivery output: expected a dictionary".to_owned());
    };
    let mut entries = output.entries().to_vec();
    entries.push(("would_shank".into(), Variant::Bool(built.would_shank)));
    Ok(Variant::Dict(Dict::new(entries)))
}
