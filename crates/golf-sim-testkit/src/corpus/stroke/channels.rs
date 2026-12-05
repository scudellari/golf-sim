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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use golf_sim_base::{corpus, variant::Variant};
    use golf_sim_stroke::channels;
    use golf_sim_swing::scheme::tape::Tape;

    use crate::corpus::read;

    fn cases(key: &str) -> Vec<Variant> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../testdata/{key}/fixture.bin"));
        let fixture = corpus::read(&path).unwrap();
        let Some(Variant::Array(cases)) = fixture.as_dict().unwrap().get("cases") else {
            panic!("{key}: expected cases");
        };
        cases.items.clone()
    }

    /// The reference built each recorded tape's head from its scheme spec on a stroke input that
    /// stroke/channels records whenever the channel case's lie is the head's. The public builder
    /// gives that spec from that input on every club and style.
    #[test]
    fn the_spec_builder_gives_each_recorded_heads_spec() {
        let mut tapes = std::collections::BTreeMap::new();
        for key in ["swing/schemes", "swing/weighted_club"] {
            for case in cases(key) {
                let case = case.as_dict().unwrap();
                let Some(Variant::Dict(input)) = case.get("input") else {
                    continue;
                };
                if let Some(tape) = input.get("tape").and_then(Tape::from_variant) {
                    let id = case.get("id").and_then(Variant::as_str).unwrap().to_owned();
                    tapes.insert(id, tape);
                }
            }
        }
        let mut clubs = std::collections::BTreeSet::new();
        let mut styles = std::collections::BTreeSet::new();
        for case in cases("stroke/channels") {
            let case = case.as_dict().unwrap();
            let id = case.get("id").and_then(Variant::as_str).unwrap();
            let Some((tape_id, lie)) = id.rsplit_once('/') else {
                continue;
            };
            let Some(tape) = tapes.get(tape_id) else {
                continue;
            };
            if tape_id.split('/').nth(2) != Some(lie) {
                continue;
            }
            let args = read::dict_at(case, "input").unwrap();
            let input = read::at(args, "input", |input| {
                super::super::delivery::delivery_input(read::dict(input)?)
            })
            .unwrap();
            let spec = channels::spec(&input).unwrap();
            assert_eq!(spec, tape.spec, "{id}");
            clubs.insert(tape.spec.club_id.clone());
            styles.insert(tape.scheme.clone());
        }
        assert_eq!(clubs.len(), 13, "every club but the putter: {clubs:?}");
        assert_eq!(styles.len(), 3, "every style: {styles:?}");
    }
}
