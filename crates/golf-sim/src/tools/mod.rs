//! The course and tuning tools. Each returns the values its reference tool prints, before the
//! command line formats them, so the reference data can check them row by row.

pub mod bag;
pub mod kit;
pub mod probe;
pub mod reach;
pub mod strategy;
pub mod sweep;
pub mod tables;

use golf_sim_physics::values::{Contact, EndReason, Zone};

/// A contact by the reference's enum key.
pub fn contact_key(contact: Contact) -> &'static str {
    match contact {
        Contact::Face => "FACE",
        Contact::LeadingEdge => "LEADING_EDGE",
        Contact::TopEdge => "TOP_EDGE",
        Contact::Sand => "SAND",
        Contact::SideEdge => "SIDE_EDGE",
        Contact::Miss => "MISS",
    }
}

/// A zone by the reference's enum key.
pub fn zone_key(zone: Zone) -> &'static str {
    match zone {
        Zone::InPlay => "IN_PLAY",
        Zone::PenaltyArea => "PENALTY_AREA",
        Zone::OutOfBounds => "OUT_OF_BOUNDS",
    }
}

/// An end reason by the reference's enum key.
pub fn end_key(end: EndReason) -> &'static str {
    match end {
        EndReason::Rest => "REST",
        EndReason::Holed => "HOLED",
        EndReason::Water => "WATER",
        EndReason::Timeout => "TIMEOUT",
        EndReason::InvalidRelease => "INVALID_RELEASE",
        EndReason::InvalidInput => "INVALID_INPUT",
    }
}
