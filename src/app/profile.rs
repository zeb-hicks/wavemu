use std::collections::{BTreeMap, BTreeSet};

use crate::meivm2::{MEM_PRIV_NV_END, MEM_PRIV_NV_START, PcSample};

use super::{code_address, source_map::CodeAddress};

/// Arrows are only drawn for instructions that reached fewer than this many destinations.
pub(super) const MAX_DYNAMIC_DESTINATIONS: usize = 5;

#[derive(Clone, Debug, Default)]
pub(super) struct Profile {
    cycles: BTreeMap<CodeAddress, u64>,
    destinations: BTreeMap<CodeAddress, BTreeSet<CodeAddress>>,
    pending_writer: Option<CodeAddress>,
    revision: u64,
}

fn next_address(address: u16) -> u16 {
    let next = address.wrapping_add(1);
    if next >= MEM_PRIV_NV_END {
        MEM_PRIV_NV_START
    } else {
        next
    }
}

/// Whether the instruction names `ri` (r7) as its destination register.
fn targets_program_counter(word: u16) -> bool {
    word >> 12 == 0xf
}

impl Profile {
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn is_empty(&self) -> bool {
        self.cycles.is_empty()
    }

    /// Folds in one cycle reported by the VM's PC history.
    pub(super) fn record(&mut self, sample: PcSample) {
        let fetched = sample.fetched;
        let executing = if fetched {
            code_address(sample.pc, sample.bank)
        } else {
            code_address(sample.ins_addr, sample.ins_bank)
        };
        *self.cycles.entry(executing).or_default() += 1;
        self.revision += 1;

        if !fetched {
            return;
        }
        if let Some(writer) = self.pending_writer.take() {
            // A pc write lands on something other than the following word or the
            // literal word which `jmp` consumes.
            let fall_through = next_address(writer.address);
            if sample.pc != fall_through && sample.pc != next_address(fall_through) {
                let destinations = self.destinations.entry(writer).or_default();
                if destinations.len() < MAX_DYNAMIC_DESTINATIONS {
                    destinations.insert(code_address(sample.pc, sample.bank));
                }
            }
        }
        if targets_program_counter(sample.ins_word) {
            self.pending_writer = Some(executing);
        }
    }

    /// Total cycles per source line, using `resolve` to map code addresses to lines.
    pub(super) fn line_cycles(
        &self,
        resolve: impl Fn(CodeAddress) -> Option<usize>,
    ) -> BTreeMap<usize, u64> {
        let mut lines = BTreeMap::new();
        for (&address, &cycles) in &self.cycles {
            if let Some(line) = resolve(address) {
                *lines.entry(line).or_default() += cycles;
            }
        }
        lines
    }

    /// Destination lines for each source line that wrote the program counter, omitting
    /// lines that reached too many distinct destinations.
    pub(super) fn line_destinations(
        &self,
        resolve: impl Fn(CodeAddress) -> Option<usize>,
    ) -> BTreeMap<usize, BTreeSet<usize>> {
        let mut lines = BTreeMap::<usize, BTreeSet<usize>>::new();
        for (&source, targets) in &self.destinations {
            let Some(source_line) = resolve(source) else {
                continue;
            };
            lines
                .entry(source_line)
                .or_default()
                .extend(targets.iter().filter_map(|&target| resolve(target)));
        }
        lines.retain(|_, targets| !targets.is_empty() && targets.len() < MAX_DYNAMIC_DESTINATIONS);
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOAD_RI: u16 = 0xf000;

    // One instruction fetch followed by `stall` stalled cycles.
    fn run_instruction(profile: &mut Profile, address: u16, word: u16, stall: u16) {
        profile.record(PcSample {
            pc: address,
            fetched: true,
            ins_addr: address,
            ins_word: word,
            ..PcSample::default()
        });
        for _ in 0..stall {
            profile.record(PcSample {
                pc: address + 1,
                ins_addr: address,
                ..PcSample::default()
            });
        }
    }

    fn line_of(address: CodeAddress) -> Option<usize> {
        Some(usize::from(address.address))
    }

    #[test]
    fn stall_cycles_are_charged_to_the_stalled_instruction() {
        let mut profile = Profile::default();
        run_instruction(&mut profile, 0x40, 0, 0);
        run_instruction(&mut profile, 0x41, 0, 4);

        let cycles = profile.line_cycles(line_of);
        assert_eq!(cycles.get(&0x40), Some(&1));
        assert_eq!(cycles.get(&0x41), Some(&5));
    }

    #[test]
    fn records_destinations_of_program_counter_writes() {
        let mut profile = Profile::default();
        for target in [0x50, 0x60, 0x50] {
            run_instruction(&mut profile, 0x42, LOAD_RI, 2);
            run_instruction(&mut profile, target, 0, 0);
        }

        let destinations = profile.line_destinations(line_of);
        assert_eq!(destinations.get(&0x42), Some(&BTreeSet::from([0x50, 0x60])));
    }

    #[test]
    fn fall_through_is_not_a_destination() {
        let mut profile = Profile::default();
        run_instruction(&mut profile, 0x42, LOAD_RI, 0);
        run_instruction(&mut profile, 0x43, 0, 0);
        run_instruction(&mut profile, 0x42, LOAD_RI, 0);
        run_instruction(&mut profile, 0x44, 0, 0);

        assert!(profile.line_destinations(line_of).is_empty());
    }

    #[test]
    fn other_instructions_are_not_program_counter_writers() {
        let mut profile = Profile::default();
        run_instruction(&mut profile, 0x42, 0x1000, 0);
        run_instruction(&mut profile, 0x80, 0, 0);

        assert!(profile.line_destinations(line_of).is_empty());
    }

    #[test]
    fn five_or_more_destinations_are_omitted() {
        let mut profile = Profile::default();
        for target in 0..4u16 {
            run_instruction(&mut profile, 0x42, LOAD_RI, 0);
            run_instruction(&mut profile, 0x80 + target, 0, 0);
        }
        assert_eq!(profile.line_destinations(line_of)[&0x42].len(), 4);

        run_instruction(&mut profile, 0x42, LOAD_RI, 0);
        run_instruction(&mut profile, 0x90, 0, 0);
        assert!(profile.line_destinations(line_of).is_empty());
    }
}
