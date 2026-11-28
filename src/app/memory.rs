use std::{cell::RefCell, rc::Rc};

use gpui_kit::ScrollHandle;
use meivm2::{MEM_BLOCK_END, MEM_BLOCK_START, SimulationVM, VMAccessPriv};

use super::{CodeAddress, CodeRegion, USER_ID};

pub(super) const ROW_HEIGHT: f32 = 24.;
pub(super) const SECTIONS: [(&str, u16, u16); 7] = [
    ("CPU registers", 0x0000, 0x0040),
    ("Private RAM", 0x0040, 0x0100),
    ("Banked RAM", 0x0100, 0x0300),
    ("Control and modules", 0x0300, 0x0400),
    ("Remote aperture (unimplemented)", 0x0400, 0x0800),
    ("Volatile private RAM (unimplemented)", 0x0800, 0x1000),
    ("Shared RAM", 0x1000, 0x3000),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Header(usize),
    Words(u16),
}

pub(super) struct MemoryView {
    pub(super) scroll: ScrollHandle,
    pub(super) expanded: [bool; SECTIONS.len()],
    pub(super) bank_override: Option<u16>,
    pub(super) selected: Vec<CodeAddress>,
    pub(super) pending_reveal: Option<u16>,
    pub(super) hovered: Option<u16>,
    cached_rows: RefCell<Option<([bool; SECTIONS.len()], Rc<Vec<Row>>)>>,
    #[cfg(test)]
    pub(super) painted_words: RefCell<Vec<(u16, Option<u16>)>>,
}

impl Default for MemoryView {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            expanded: [true, true, true, false, false, false, false],
            bank_override: Some(MEM_BLOCK_START as u16),
            selected: Vec::new(),
            pending_reveal: None,
            hovered: None,
            cached_rows: RefCell::new(None),
            #[cfg(test)]
            painted_words: RefCell::new(Vec::new()),
        }
    }
}

impl MemoryView {
    pub(super) fn bank(&self, active: u16) -> u16 {
        self.bank_override.unwrap_or(active)
    }

    pub(super) fn rows(&self) -> Rc<Vec<Row>> {
        if let Some((expanded, rows)) = &*self.cached_rows.borrow()
            && *expanded == self.expanded
        {
            return rows.clone();
        }
        let mut rows = Vec::new();
        for (index, &(_, start, end)) in SECTIONS.iter().enumerate() {
            rows.push(Row::Header(index));
            if self.expanded[index] {
                rows.extend((start..end).step_by(4).map(Row::Words));
            }
        }
        let rows = Rc::new(rows);
        *self.cached_rows.borrow_mut() = Some((self.expanded, rows.clone()));
        rows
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WordInfo {
    pub(super) name: String,
    pub(super) description: &'static str,
}

pub(super) fn module_word(vm: &SimulationVM, address: u16) -> Option<(u16, u16)> {
    if !(0x0300..0x0400).contains(&address) {
        return None;
    }
    let user = vm.find_user(USER_ID)?;
    let offset = address - 0x0300;
    let slot = offset / 0x20;
    let module = if slot == 0 {
        1
    } else {
        user.proc.mod_selects[usize::from(slot - 1)]
    };
    Some((module, offset % 0x20))
}

pub(super) fn word_info(vm: &SimulationVM, address: u16) -> Option<WordInfo> {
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
    let (module, word) = module_word(vm, address)?;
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
        0x1000..=0x2fff => Some(vm.read_shared(address)),
        _ => None,
    }
}
