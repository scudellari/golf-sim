//! A host's own scheme, written against the trait's required methods before panels and cues, still
//! compiles and shows nothing the trait added since.

use golf_sim_swing::scheme::{
    Judged, Placement, Scheme, checkpoint::Window, panel::Panel, stamp::Stamp, tape::Tape,
};

struct HostScheme {
    tape: Tape,
}

impl Scheme for HostScheme {
    fn tape(&self) -> &Tape {
        &self.tape
    }
    fn tape_mut(&mut self) -> &mut Tape {
        &mut self.tape
    }
    fn on_stamp(&mut self, _stamp: Stamp) {}
    fn advance(&mut self, _usec: i64) {}
    fn is_done(&self) -> bool {
        false
    }
    fn impact_usec(&self) -> i64 {
        -1
    }
    fn top_usec(&self) -> i64 {
        -1
    }
    fn judge_version(&self) -> &'static str {
        "host-1"
    }
    fn lanes(&self) -> Vec<&'static str> {
        vec!["swing"]
    }
    fn help(&self) -> String {
        String::new()
    }
    fn judged(&self, _placed: &Placement<'_>) -> Option<Judged> {
        None
    }
    fn windows(&self) -> Vec<Window> {
        Vec::new()
    }
    fn demos(&self, _last: Option<&Tape>) -> Vec<Tape> {
        Vec::new()
    }
}

#[test]
fn a_host_scheme_with_the_methods_before_panels_shows_an_empty_panel_and_no_cue() {
    let scheme = HostScheme {
        tape: Tape::default(),
    };
    assert_eq!(scheme.panel_at(0), Panel::default());
    assert_eq!(scheme.panel_at(0).at_usec, -1, "a panel of no instant");
    assert!(scheme.panel_at(0).lanes.is_empty());
    assert!(scheme.cue_at(0).is_none());
    assert!(!scheme.cues());
}
