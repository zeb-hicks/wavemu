use std::{rc::Rc, sync::Arc};

use crate::meivm2::{
    MEM_BLOCK_END, MEM_BLOCK_START, MEM_PRIV_V_END, MEM_PRIV_V_START, SimulationVM, VMAccessPriv,
};
use gpui_kit::ScrollHandle;

use super::{CodeAddress, CodeRegion, USER_ID, source_map::MappedWord};

#[cfg(test)]
use std::cell::RefCell;

pub(super) const ROW_HEIGHT: f32 = 24.;
const CPU_REGISTERS_SECTION: usize = 0;
pub(super) const SECTIONS: [(&str, u16, u16); 7] = [
    ("CPU registers", 0x0000, 0x0040),
    ("Private RAM", 0x0040, 0x0100),
    ("Banked RAM", 0x0100, 0x0300),
    ("Control and modules", 0x0300, 0x0400),
    ("Remote aperture", 0x0400, 0x0800),
    ("Volatile private RAM", MEM_PRIV_V_START, MEM_PRIV_V_END),
    ("Shared RAM", 0x1000, 0x3000),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Header(usize),
    Words(u16),
    Ellipsis(u16, u16),
}

#[derive(PartialEq, Eq)]
pub(super) struct MemorySnapshot {
    expanded: [bool; SECTIONS.len()],
    pub(super) active_bank: u16,
    bank: u16,
    values: Vec<Option<u16>>,
    module_selects: Option<[u16; 7]>,
}

impl MemorySnapshot {
    pub(super) fn capture(vm: &SimulationVM, expanded: [bool; SECTIONS.len()], bank: u16) -> Self {
        let mut values = vec![None; 0x3000];
        for (index, &(_, start, end)) in SECTIONS.iter().enumerate() {
            if expanded[index] {
                for address in start..end {
                    values[usize::from(address)] = value(vm, address, bank);
                }
            }
        }
        let user = vm.find_user(USER_ID);
        Self {
            expanded,
            active_bank: user.map_or(0, |user| user.proc.bank1_select),
            bank,
            values,
            module_selects: user.map(|user| user.proc.mod_selects),
        }
    }

    pub(super) fn value(&self, address: u16) -> Option<u16> {
        self.values.get(usize::from(address)).copied().flatten()
    }

    pub(super) fn module_word(&self, address: u16) -> Option<(u16, u16)> {
        if !(0x0300..0x0400).contains(&address) {
            return None;
        }
        let selects = self.module_selects?;
        let offset = address - 0x0300;
        let slot = offset / 0x20;
        let module = if slot == 0 {
            1
        } else {
            selects[usize::from(slot - 1)]
        };
        Some((module, offset % 0x20))
    }

    pub(super) fn word_info(&self, address: u16) -> Option<WordInfo> {
        word_info(address, self.module_word(address))
    }
}

pub(super) struct RowInput {
    snapshot: Arc<MemorySnapshot>,
    mappings: Vec<CodeAddress>,
}

impl PartialEq for RowInput {
    fn eq(&self, other: &Self) -> bool {
        self.snapshot.expanded == other.snapshot.expanded
            && self.snapshot.bank == other.snapshot.bank
            && self.snapshot.values[0x40..] == other.snapshot.values[0x40..]
            && self.mappings == other.mappings
    }
}

impl Eq for RowInput {}

impl RowInput {
    pub(super) fn new(snapshot: Arc<MemorySnapshot>, mappings: &[MappedWord]) -> Self {
        Self {
            snapshot,
            mappings: mappings.iter().map(|mapping| mapping.location).collect(),
        }
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        build_rows(
            self.snapshot.expanded,
            self.snapshot.bank,
            |address| self.snapshot.value(address),
            |location| self.mappings.binary_search(&location).is_ok(),
        )
    }

    pub(super) fn matches(&self, expanded: [bool; SECTIONS.len()], bank: u16) -> bool {
        self.snapshot.expanded == expanded && self.snapshot.bank == bank
    }
}

pub(super) struct MemoryView {
    pub(super) scroll: ScrollHandle,
    pub(super) expanded: [bool; SECTIONS.len()],
    pub(super) bank_override: Option<u16>,
    pub(super) selected: Vec<CodeAddress>,
    pub(super) pending_reveal: Option<u16>,
    pub(super) hovered: Option<u16>,
    rows: Rc<Vec<Row>>,
    #[cfg(test)]
    pub(super) painted_words: RefCell<Vec<(u16, Option<u16>)>>,
}

impl Default for MemoryView {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            expanded: [true, true, true, false, false, false, false],
            bank_override: None,
            selected: Vec::new(),
            pending_reveal: None,
            hovered: None,
            rows: Rc::new(Vec::new()),
            #[cfg(test)]
            painted_words: RefCell::new(Vec::new()),
        }
    }
}

impl MemoryView {
    pub(super) fn bank(&self, active: u16) -> u16 {
        self.bank_override.unwrap_or_else(|| {
            if (MEM_BLOCK_START..MEM_BLOCK_END).contains(&usize::from(active)) {
                active
            } else {
                MEM_BLOCK_START as u16
            }
        })
    }

    pub(super) fn rows(&self) -> Rc<Vec<Row>> {
        self.rows.clone()
    }

    #[cfg(test)]
    pub(super) fn update_rows(&mut self, vm: &SimulationVM, mappings: &[MappedWord]) -> bool {
        let active = vm
            .find_user(USER_ID)
            .map_or(0, |user| user.proc.bank1_select);
        let bank = self.bank(active);
        let rows = build_rows(
            self.expanded,
            bank,
            |address| value(vm, address, bank),
            |location| {
                mappings
                    .binary_search_by_key(&location, |mapping| mapping.location)
                    .is_ok()
            },
        );
        self.replace_rows(rows)
    }

    pub(super) fn update_snapshot(
        &mut self,
        snapshot: &MemorySnapshot,
        mappings: &[MappedWord],
    ) -> bool {
        let rows = build_rows(
            snapshot.expanded,
            snapshot.bank,
            |address| snapshot.value(address),
            |location| {
                mappings
                    .binary_search_by_key(&location, |mapping| mapping.location)
                    .is_ok()
            },
        );
        self.replace_rows(rows)
    }

    pub(super) fn replace_rows(&mut self, rows: Vec<Row>) -> bool {
        if *self.rows == rows {
            return false;
        }
        self.rows = Rc::new(rows);
        true
    }

    pub(super) fn reveal(&mut self, locations: Vec<CodeAddress>, active_bank: u16) {
        if let Some(first) = locations.first().copied() {
            if let CodeRegion::Bank(bank) = first.region
                && self.bank(active_bank) != bank
            {
                self.bank_override = Some(bank);
            }
            for location in &locations {
                if let Some(index) = SECTIONS
                    .iter()
                    .position(|&(_, start, end)| (start..end).contains(&location.address))
                {
                    self.expanded[index] = true;
                }
            }
            self.pending_reveal = Some(first.address & !3);
            self.selected = locations;
        }
    }
}

fn build_rows(
    expanded: [bool; SECTIONS.len()],
    bank: u16,
    read: impl Fn(u16) -> Option<u16>,
    mapped: impl Fn(CodeAddress) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, &(_, start, end)) in SECTIONS.iter().enumerate() {
        rows.push(Row::Header(index));
        if expanded[index] {
            if index == CPU_REGISTERS_SECTION {
                rows.extend((start..end).step_by(4).map(Row::Words));
                continue;
            }
            let region = if index == 2 {
                CodeRegion::Bank(bank)
            } else {
                CodeRegion::Private
            };
            let blank_row = |address| {
                let row_value = read(address);
                (matches!(row_value, None | Some(0))
                    && (address..address + 4).all(|word| {
                        read(word) == row_value
                            && !mapped(CodeAddress {
                                region,
                                address: word,
                            })
                    }))
                .then_some(row_value)
            };
            let mut address = start;
            while address < end {
                let Some(row_value) = blank_row(address) else {
                    rows.push(Row::Words(address));
                    address += 4;
                    continue;
                };
                let run_start = address;
                address += 4;
                while address < end && blank_row(address) == Some(row_value) {
                    address += 4;
                }
                if address - run_start >= 16 {
                    rows.push(Row::Words(run_start));
                    rows.push(Row::Ellipsis(run_start + 4, address - 4));
                    rows.push(Row::Words(address - 4));
                } else {
                    rows.extend((run_start..address).step_by(4).map(Row::Words));
                }
            }
        }
    }
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WordInfo {
    pub(super) name: String,
    pub(super) description: &'static str,
}

fn word_info(address: u16, module_word: Option<(u16, u16)>) -> Option<WordInfo> {
    if address < 0x40 {
        let index = address / 4;
        let (register, description) = match index {
            0..=7 => (
                format!("C{index}"),
                "Constant register; loaded from the constant register store.",
            ),
            8..=14 => (
                format!("R{}", index - 8),
                "General-purpose read/write register.",
            ),
            _ if address % 4 == 0 => (
                "RI".to_owned(),
                "Program counter; points to the next instruction.",
            ),
            _ => (
                "RI".to_owned(),
                "Instruction register; this component is available for general use.",
            ),
        };
        return Some(WordInfo {
            name: format!(
                "{register}.{}",
                ["X", "Y", "Z", "W"][usize::from(address % 4)]
            ),
            description,
        });
    }
    let (module, word) = module_word?;
    let (name, description) = match (module, word) {
        (1 | 2, 0) => (
            "CSTA",
            "Core status; bit 0 indicates running and can start the core.",
        ),
        (1 | 2, 1 | 0x18) => ("CID", "Core ID and control-area module ID."),
        (1 | 2, 2) => (
            "CPRT",
            "Core protection settings for memory access and exceptions.",
        ),
        (1 | 2, 4) => (
            "CCRL",
            "Constant register reload; writing copies the store into the core's C registers.",
        ),
        (1 | 2, 5..=7) => ("CUID", "Core user ID; a three-word value."),
        (1 | 2, 8..=11) => (
            "CER",
            "Core exception register; supplies the instruction register on an exception.",
        ),
        (1 | 2, 12..=15) => (
            "CRI",
            "Core instruction register save; receives RI on an exception.",
        ),
        (1 | 2, 0x11 | 0x12) => (
            "CBK",
            "Core bank select; selects the bank mapped into banked RAM.",
        ),
        (1 | 2, 0x19..=0x1f) => {
            return Some(WordInfo {
                name: format!("CMS{}", word - 0x18),
                description: "Core module selection; selects the module ID mapped into this slot.",
            });
        }
        (0x4000 | 0x4040 | 0x4050, 0) => ("MSTS", "Module status."),
        (0x4000 | 0x4040 | 0x4050, 1) => ("MMID", "Module ID."),
        (0x4000, 4) => (
            "RRVx",
            "Requested relative X velocity; signed 8.8 fixed point.",
        ),
        (0x4000, 5) => (
            "RRVy",
            "Requested relative Y velocity; signed 8.8 fixed point.",
        ),
        (0x4000, 6) => ("RRVz", "Flight control scratch memory."),
        (0x4000, 8) => (
            "CRVx",
            "Current relative X velocity; signed 8.8 fixed point.",
        ),
        (0x4000, 9) => (
            "CRVy",
            "Current relative Y velocity; signed 8.8 fixed point.",
        ),
        (0x4000, 12) => (
            "RH",
            "Requested heading; absolute or relative according to engine mode.",
        ),
        (0x4000, 0x10) => ("CAH", "Current absolute heading."),
        (0x4000, 0x14) => ("EEN", "Engine enable and heading mode flags."),
        (0x4000, 0x1c) => ("SHCC", "Ship colour."),
        (0x4000, 0x1d) => (
            "SHCM",
            "Ship colour mix; controls blending with the background.",
        ),
        (0x4040, 7) => ("RNSR", "Radar number of signatures returned."),
        (0x4040, 4) => (
            "RSSH",
            "Radar scan heading; 0xFFFF enables automatic scanning.",
        ),
        (0x4040, 6) => ("RHLS", "Radar heading of the last scan."),
        (0x4040, 8..=31) if word % 4 == 0 => ("RSDT", "Radar signature distance in pixels."),
        (0x4040, 8..=31) => (
            "RSID",
            "Radar signature ID; a three-word value usable as a NAV target.",
        ),
        (0x4050, 4) => ("NASx", "NAV current absolute screen X position in pixels."),
        (0x4050, 5) => ("NASy", "NAV current absolute screen Y position in pixels."),
        (0x4050, 8) => ("NTSx", "NAV target absolute screen X position in pixels."),
        (0x4050, 9) => ("NTSy", "NAV target absolute screen Y position in pixels."),
        (0x4050, 10) => ("NTSz", "NAV scratch memory."),
        (0x4050, 11) => ("NTSw", "NAV scratch memory."),
        (0x4050, 12) => (
            "NTGT",
            "NAV target selector: fixed point, beacon, nearest signature, or signature.",
        ),
        (0x4050, 13..=15) => ("NTGI", "NAV target ID; a three-word signature ID."),
        (0x4050, 0x10) => ("NRDx", "NAV target relative X distance."),
        (0x4050, 0x11) => ("NRDy", "NAV target relative Y distance."),
        (0x4050, 0x14) => ("NRVx", "NAV target relative X velocity."),
        (0x4050, 0x15) => ("NRVy", "NAV target relative Y velocity."),
        (0x4050, 0x18) => ("NAHT", "NAV absolute heading towards the target."),
        (0x4050, 0x1a) => ("NAHF", "NAV absolute heading away from the target."),
        (0x4050, 0x1c) => ("NRHT", "NAV relative heading towards the target."),
        (0x4050, 0x1e) => ("NRHF", "NAV relative heading away from the target."),
        (0x1001 | 0x1002, _) => {
            return Some(WordInfo {
                name: format!(
                    "CS{}.{}",
                    word / 4,
                    ["X", "Y", "Z", "W"][usize::from(word % 4)]
                ),
                description: "Constant register store; supplies C register values on reload.",
            });
        }
        _ => return None,
    };
    Some(WordInfo {
        name: name.to_owned(),
        description,
    })
}
pub(super) fn value(vm: &SimulationVM, address: u16, bank: u16) -> Option<u16> {
    let user = vm.find_user(USER_ID)?;
    match address {
        0x0000..=0x00ff => Some(user.read_priv(0, address)),
        0x0100..=0x02ff => {
            if !(MEM_BLOCK_START..MEM_BLOCK_END).contains(&usize::from(bank)) {
                return None;
            }
            Some(
                user.mem_blocks
                    .get(usize::from(bank) - MEM_BLOCK_START)
                    .map_or(0, |block| block.mem[usize::from(address - 0x0100)]),
            )
        }
        0x0300..=0x03ff => user.inspect_io(0, address),
        MEM_PRIV_V_START..MEM_PRIV_V_END => Some(user.read_priv(0, address)),
        0x1000..=0x2fff => Some(vm.read_shared(address)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank_view() -> (MemoryView, Box<SimulationVM>) {
        let mut vm = SimulationVM::new();
        vm.make_user(USER_ID).proc.bank1_select = MEM_BLOCK_START as u16;
        let mut view = MemoryView::default();
        view.expanded = [false, false, true, false, false, false, false];
        (view, vm)
    }

    fn mapping(bank: u16, address: u16) -> MappedWord {
        MappedWord {
            location: CodeAddress {
                region: CodeRegion::Bank(bank),
                address,
            },
            source: 0..1,
            source_parts: vec![0..1],
            dim_link: false,
            generated: false,
        }
    }

    #[test]
    fn captured_rows_match_live_inspection() {
        let (mut view, mut vm) = bank_view();
        view.expanded.fill(true);
        vm.make_user(USER_ID).write_priv(0, 0x104, 0x1234);
        vm.make_user(USER_ID)
            .write_priv(0, MEM_PRIV_V_START, 0x5678);
        let mappings = [mapping(MEM_BLOCK_START as u16, 0x120)];
        for bank in [MEM_BLOCK_START as u16, 0] {
            view.bank_override = Some(bank);
            view.update_rows(&vm, &mappings);
            let snapshot = Arc::new(MemorySnapshot::capture(&vm, view.expanded, bank));
            let input = RowInput::new(snapshot, &mappings);
            assert_eq!(input.rows(), *view.rows());
            assert_eq!(input.snapshot.value(MEM_PRIV_V_START), Some(0x5678));
        }
    }

    #[test]
    fn row_inputs_ignore_register_only_changes() {
        let (mut view, mut vm) = bank_view();
        view.expanded[0] = true;
        let before = RowInput::new(
            Arc::new(MemorySnapshot::capture(&vm, view.expanded, 0x10)),
            &[],
        );
        vm.make_user(USER_ID).write_priv(0, 0x20, 1);
        let registers_changed = RowInput::new(
            Arc::new(MemorySnapshot::capture(&vm, view.expanded, 0x10)),
            &[],
        );
        assert!(before == registers_changed);
        vm.make_user(USER_ID).write_priv(0, 0x180, 1);
        let memory_changed = RowInput::new(
            Arc::new(MemorySnapshot::capture(&vm, view.expanded, 0x10)),
            &[],
        );
        assert!(before != memory_changed);
    }

    #[test]
    fn default_view_follows_valid_banks_and_falls_back_to_bank_zero() {
        let mut view = MemoryView::default();
        assert_eq!(view.bank_override, None);
        assert_eq!(view.bank(0), MEM_BLOCK_START as u16);
        assert_eq!(
            view.bank((MEM_BLOCK_START - 1) as u16),
            MEM_BLOCK_START as u16
        );
        assert_eq!(view.bank(0x12), 0x12);
        assert_eq!(
            view.bank((MEM_BLOCK_END - 1) as u16),
            (MEM_BLOCK_END - 1) as u16
        );
        assert_eq!(view.bank(MEM_BLOCK_END as u16), MEM_BLOCK_START as u16);
        assert_eq!(view.bank(u16::MAX), MEM_BLOCK_START as u16);
        view.bank_override = Some(0x11);
        assert_eq!(view.bank(0), 0x11);
        assert_eq!(view.bank(0x12), 0x11);
    }

    #[test]
    fn cpu_register_rows_are_never_elided() {
        let mut vm = SimulationVM::new();
        let mut view = MemoryView::default();
        view.expanded = [true, true, false, false, false, false, false];
        for with_user in [false, true] {
            if with_user {
                vm.make_user(USER_ID).write_priv(0, 0x20, 1);
            }
            view.update_rows(&vm, &[]);
            let rows = view.rows();
            let expected = (0..0x40).step_by(4).map(Row::Words).collect::<Vec<_>>();
            assert_eq!(rows[0], Row::Header(0));
            assert_eq!(&rows[1..17], expected);
            assert_eq!(rows[17], Row::Header(1));
            assert!(rows.contains(&Row::Ellipsis(0x44, 0xfc)));
        }
        view.expanded[0] = false;
        view.update_rows(&vm, &[]);
        assert_eq!(&view.rows()[..2], &[Row::Header(0), Row::Header(1)]);
    }

    #[test]
    fn blank_runs_are_elided_anywhere_when_at_least_four_rows_long() {
        let (mut view, mut vm) = bank_view();
        let user = vm.find_user_mut(USER_ID).unwrap();
        for address in [0x110, 0x120, 0x134, 0x144, 0x2fc] {
            user.write_priv(0, address, 1);
        }
        view.update_rows(&vm, &[]);
        let rows = view.rows();
        let index = rows.iter().position(|row| *row == Row::Header(2)).unwrap();
        assert_eq!(
            &rows[index + 1..index + 17],
            &[
                Row::Words(0x100),
                Row::Ellipsis(0x104, 0x10c),
                Row::Words(0x10c),
                Row::Words(0x110),
                Row::Words(0x114),
                Row::Words(0x118),
                Row::Words(0x11c),
                Row::Words(0x120),
                Row::Words(0x124),
                Row::Ellipsis(0x128, 0x130),
                Row::Words(0x130),
                Row::Words(0x134),
                Row::Words(0x138),
                Row::Words(0x13c),
                Row::Words(0x140),
                Row::Words(0x144),
            ]
        );
        assert!(rows.contains(&Row::Ellipsis(0x14c, 0x2f8)));
        assert!(rows.contains(&Row::Words(0x2fc)));
    }

    #[test]
    fn trailing_zero_run_changes_follow_live_values() {
        let (mut view, mut vm) = bank_view();
        let user = vm.find_user_mut(USER_ID).unwrap();
        user.write_priv(0, 0x2ec, 1);
        user.write_priv(0, 0x2f0, 1);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Words(0x2f4)));
        assert!(view.rows().contains(&Row::Words(0x2f8)));
        assert!(view.rows().contains(&Row::Words(0x2fc)));

        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0x2f0, 0);
        view.update_rows(&vm, &[]);
        let rows = view.rows();
        let index = rows
            .iter()
            .position(|row| *row == Row::Words(0x2f0))
            .unwrap();
        assert_eq!(
            &rows[index..index + 3],
            &[
                Row::Words(0x2f0),
                Row::Ellipsis(0x2f4, 0x2fc),
                Row::Words(0x2fc)
            ]
        );

        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0x2fc, 1);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Words(0x2f4)));
        assert!(view.rows().contains(&Row::Words(0x2f8)));
    }

    #[test]
    fn interior_runs_split_and_merge_when_values_or_mappings_change() {
        let (mut view, mut vm) = bank_view();
        let bank = MEM_BLOCK_START as u16;
        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0x2fc, 1);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2f8)));
        assert!(!view.rows().contains(&Row::Words(0x180)));

        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0x182, 1);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Words(0x180)));
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x17c)));
        assert!(view.rows().contains(&Row::Ellipsis(0x188, 0x2f8)));

        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0x182, 0);
        view.update_rows(&vm, &[mapping(bank, 0x182)]);
        assert!(view.rows().contains(&Row::Words(0x180)));
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x17c)));
        assert!(view.rows().contains(&Row::Ellipsis(0x188, 0x2f8)));

        view.update_rows(&vm, &[mapping(bank + 1, 0x182)]);
        assert!(!view.rows().contains(&Row::Words(0x180)));
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2f8)));
    }

    #[test]
    fn mapped_rows_split_unavailable_runs() {
        let (mut view, vm) = bank_view();
        view.expanded = [false, false, false, false, true, true, false];
        let mut mapped = mapping(0, 0x501);
        mapped.location.region = CodeRegion::Private;
        view.update_rows(&vm, &[mapped]);
        let rows = view.rows();
        assert!(rows.contains(&Row::Ellipsis(0x404, 0x4fc)));
        assert!(rows.contains(&Row::Words(0x500)));
        assert!(rows.contains(&Row::Ellipsis(0x508, 0x7fc)));
        assert!(rows.contains(&Row::Ellipsis(0x804, 0xffc)));
    }

    #[test]
    fn volatile_memory_rows_follow_live_values() {
        let mut vm = SimulationVM::new();
        vm.make_user(USER_ID);
        let mut view = MemoryView::default();
        view.expanded = [false, false, false, false, false, true, false];
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Ellipsis(0x804, 0xffc)));

        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0xff8, 1);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Words(0xff8)));
        assert!(view.rows().contains(&Row::Ellipsis(0x804, 0xff4)));
        assert!(view.rows().contains(&Row::Words(0xffc)));

        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0xff8, 0);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Ellipsis(0x804, 0xffc)));
    }

    #[test]
    fn mapped_rows_interrupt_runs_in_the_viewed_bank() {
        let (mut view, mut vm) = bank_view();
        let bank = MEM_BLOCK_START as u16;
        let block_count = vm.find_user(USER_ID).unwrap().mem_blocks.len();
        view.update_rows(&vm, &[mapping(bank, 0x2e5)]);
        assert_eq!(vm.find_user(USER_ID).unwrap().mem_blocks.len(), block_count);
        let rows = view.rows();
        assert!(rows.contains(&Row::Words(0x2e4)));
        assert!(rows.contains(&Row::Words(0x2e8)));
        assert!(rows.contains(&Row::Ellipsis(0x2ec, 0x2fc)));
        view.update_rows(&vm, &[mapping(bank, 0x2ff)]);
        assert!(view.rows().contains(&Row::Words(0x2fc)));
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2f8)));

        view.update_rows(&vm, &[mapping(bank + 1, 0x2ff)]);
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2fc)));
        vm.find_user_mut(USER_ID).unwrap().write_priv(0, 0x2fc, 1);
        view.bank_override = Some(bank + 1);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2fc)));
        view.bank_override = Some(bank);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Words(0x2fc)));
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2f8)));
        view.bank_override = Some(0);
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Ellipsis(0x104, 0x2fc)));

        view.update_rows(&vm, &[mapping(0, 0x2f3)]);
        assert!(view.rows().contains(&Row::Words(0x2f0)));
        assert!(view.rows().contains(&Row::Words(0x2f4)));
        assert!(view.rows().contains(&Row::Words(0x2fc)));
        view.update_rows(&vm, &[mapping(0, 0x2ef)]);
        let rows = view.rows();
        let index = rows
            .iter()
            .position(|row| *row == Row::Words(0x2ec))
            .unwrap();
        assert_eq!(
            &rows[index..index + 4],
            &[
                Row::Words(0x2ec),
                Row::Words(0x2f0),
                Row::Ellipsis(0x2f4, 0x2fc),
                Row::Words(0x2fc),
            ]
        );

        view.expanded = [false, false, false, false, true, false, false];
        view.update_rows(&vm, &[]);
        assert!(view.rows().contains(&Row::Words(0x400)));
        assert!(view.rows().contains(&Row::Ellipsis(0x404, 0x7fc)));
        assert!(view.rows().contains(&Row::Words(0x7fc)));

        view.bank_override = Some(bank + 1);
        view.expanded = [false, true, true, false, false, false, false];
        view.update_rows(&vm, &[]);
        let rows = view.rows();
        let header = rows.iter().position(|row| *row == Row::Header(1)).unwrap();
        assert_eq!(
            &rows[header..header + 8],
            &[
                Row::Header(1),
                Row::Words(0x40),
                Row::Ellipsis(0x44, 0xfc),
                Row::Words(0xfc),
                Row::Header(2),
                Row::Words(0x100),
                Row::Ellipsis(0x104, 0x2fc),
                Row::Words(0x2fc),
            ]
        );
    }
}
