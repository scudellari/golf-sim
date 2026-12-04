//! A single-precision number prints as the engine prints a vector's component. The pairs are
//! single-precision bit patterns and the engine's text of `Vector2(x, 0)`, from 20,000 recorded.

use golf_sim_base::variant::single_text;

#[test]
fn a_number_prints_as_the_engine_prints_it() {
    for (bits, want) in [
        (0, "0.0"),
        (2_998_815_107, "-0.0"),
        (1_232_150_261, "987631.3"),
        (964_941_879, "0.000251"),
        (3_415_618_955, "-19688214.0"),
        (3_381_416_583, "-1149521"),
        (3_258_707_837, "-46.98388"),
        (1_003_100_873, "0.006168"),
        (1_120_412_736, "100.0708"),
        (923_786_683, "0.000009"),
    ] {
        let x = f64::from(f32::from_bits(bits));
        assert_eq!(single_text(x), want, "{x}");
    }
}
