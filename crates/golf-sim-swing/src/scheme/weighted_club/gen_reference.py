"""Writes golf-sim's Weighted Club reference table (table.rs) from the reference's reference.gd.

usage: python3 -I gen_reference.py <reference.gd> <table.rs>
Every number keeps its bits: the reference writes each float64 as the hex of its little-endian
bytes, and the Rust table holds the same bits as u64 literals.
"""
import re
import struct
import sys


def floats(hex_text):
    raw = bytes.fromhex(hex_text)
    return [struct.unpack("<Q", raw[k:k + 8])[0] for k in range(0, len(raw), 8)]


def bits(values):
    return "[" + ", ".join(f"0x{v:016x}" for v in values) + "]"


def main(source, target):
    text = open(source).read()
    consts = dict(re.findall(r'^const (\w+) := "?([^"\n]+)"?$', text, re.M))
    entries = re.split(r'\n\t# ', text.split("const BODIES := {", 1)[1])[1:]
    out = []
    for entry in entries:
        club = re.search(r'"club": "(\w+)"', entry).group(1)
        body = floats(re.search(r'"body": "([0-9a-f]+)"', entry).group(1))
        tempo = floats(re.search(r'"tempo_s": "([0-9a-f]+)"', entry).group(1))
        pace = floats(re.search(r'"pace_s": "([0-9a-f]+)"', entry).group(1))
        gains = floats(re.search(r'"decel_gains": "([0-9a-f]+)"', entry).group(1))
        levels = []
        for level in re.finditer(r'\{"release_after_top_usec": (\d+), "rows": \[(.*?)\]\}', entry, re.S):
            rows = floats("".join(re.findall(r'"([0-9a-f]+)"', level.group(2))))
            levels.append((int(level.group(1)), rows))
        assert len(levels) == 3, club
        level_text = ",\n".join(
            f"            Level {{\n                release_after_top_usec: {usec},\n"
            f"                rows: &{bits(rows)},\n            }}" for usec, rows in levels)
        out.append(
            f"    Entry {{\n        club: \"{club}\",\n        body: {bits(body)},\n"
            f"        tempo_s: 0x{tempo[0]:016x},\n        pace_s: 0x{pace[0]:016x},\n"
            f"        decel_gains: {bits(gains)},\n        levels: [\n{level_text},\n        ],\n    }}")
    header = f'''//! Weighted Club's reference table, written from the reference's own by gen_reference.py: for
//! each club body, the reference downswing's tempo and pace, the pendulum's response to a slowing
//! turn, and on each level the reference's let-go after its top and, per reach step from
//! FIRST_STEP to LAST_STEP, the reference's arm speed held into the ball and its arm angle at the
//! let-go as a share of its top. Every number is the bits of a float64.
// Generated: do not edit by hand.

pub const STROKE_VERSION: &str = "{consts["STROKE_VERSION"]}";
pub const PENDULUM_VERSION: &str = "{consts["PENDULUM_VERSION"]}";
pub const FIRST_STEP: i64 = {consts["FIRST_STEP"]};
pub const LAST_STEP: i64 = {consts["LAST_STEP"]};
/// The club a spec with no body swings.
pub const DEFAULT_CLUB: &str = "7iron";

pub struct Level {{
    pub release_after_top_usec: i64,
    /// Per reach step, the arm hold and the release share.
    pub rows: &'static [u64],
}}

pub struct Entry {{
    pub club: &'static str,
    pub body: [u64; 5],
    pub tempo_s: u64,
    pub pace_s: u64,
    pub decel_gains: [u64; 4],
    pub levels: [Level; 3],
}}

#[rustfmt::skip]
pub const BODIES: [Entry; {len(out)}] = [
'''
    open(target, "w").write(header + ",\n".join(out) + ",\n];\n")


if __name__ == "__main__":
    main(*sys.argv[1:])
