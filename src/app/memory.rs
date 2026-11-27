use gpui_kit::{ScrollStrategy, UniformListScrollHandle};
use meivm2::{MEM_BLOCK_END, MEM_BLOCK_START, SimulationVM, VMAccessPriv};

use super::{CodeAddress, CodeRegion, USER_ID};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Header(usize),
    Words(u16),
}

pub(super) const SECTIONS: [(&str, u32, u32); 7] = [
    ("CPU registers", 0x0000, 0x0040),
    ("Private RAM", 0x0040, 0x0100),
    ("Banked RAM", 0x0100, 0x0300),
    ("Control and modules", 0x0300, 0x0400),
    ("Remote aperture (unimplemented)", 0x0400, 0x0800),
    ("Volatile private RAM (unimplemented)", 0x0800, 0x1000),
    ("Shared RAM", 0x1000, 0x3000),
];

pub(super) struct MemoryView {
    pub(super) expanded: [bool; SECTIONS.len()],
    pub(super) bank_override: Option<u16>,
    pub(super) selected: Vec<CodeAddress>,
    pub(super) scroll: UniformListScrollHandle,
}

impl Default for MemoryView {
    fn default() -> Self {
        Self {
            expanded: [true, true, true, false, false, false, false],
            bank_override: None,
            selected: Vec::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }
}

impl MemoryView {
    pub(super) fn bank(&self, active: u16) -> u16 {
        self.bank_override.unwrap_or(active)
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (index, &(_, start, end)) in SECTIONS.iter().enumerate() {
            rows.push(Row::Header(index));
            if self.expanded[index] {
                rows.extend(
                    (start..end)
                        .step_by(4)
                        .map(|address| Row::Words(address as u16)),
                );
            }
        }
        rows
    }

    pub(super) fn reveal(&mut self, locations: Vec<CodeAddress>, active_bank: u16) {
        if let Some(first) = locations.first().copied() {
            if let CodeRegion::Bank(bank) = first.region {
                if self.bank(active_bank) != bank {
                    self.bank_override = Some(bank);
                }
            }
            for location in &locations {
                if let Some(index) = section_for(location.address) {
                    self.expanded[index] = true;
                }
            }
            self.selected = locations;
            if let Some(index) = self
                .rows()
                .iter()
                .position(|row| *row == Row::Words(first.address & !3))
            {
                self.scroll.scroll_to_item(index, ScrollStrategy::Center);
            }
        }
    }
}

pub(super) fn section_for(address: u16) -> Option<usize> {
    SECTIONS
        .iter()
        .position(|&(_, start, end)| (start..end).contains(&u32::from(address)))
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

pub(super) fn word_name(vm: &SimulationVM, address: u16) -> Option<String> {
    if address < 0x40 {
        let index = address / 4;
        let register = match index {
            0..=7 => format!("C{index}"),
            8..=14 => format!("R{}", index - 8),
            _ => "RI".to_owned(),
        };
        return Some(format!(
            "{register}.{}",
            ["X", "Y", "Z", "W"][usize::from(address % 4)]
        ));
    }
    let (module, word) = module_word(vm, address)?;
    let name = match (module, word) {
        (1 | 2, 0) => "CSTA",
        (1 | 2, 1 | 0x18) => "CID",
        (1 | 2, 2) => "CPRT",
        (1 | 2, 4) => "CCRL",
        (1 | 2, 5..=7) => "CUID",
        (1 | 2, 8..=11) => "CER",
        (1 | 2, 12..=15) => "CRI",
        (1 | 2, 0x11 | 0x12) => "CBK",
        (1 | 2, 0x19..=0x1f) => return Some(format!("CMS{}", word - 0x18)),
        (0x4000 | 0x4040 | 0x4050, 0) => "MSTS",
        (0x4000 | 0x4040 | 0x4050, 1) => "MMID",
        (0x4000, 4) => "RRVx",
        (0x4000, 5) => "RRVy",
        (0x4000, 6) => "RRVz",
        (0x4000, 8) => "CRVx",
        (0x4000, 9) => "CRVy",
        (0x4000, 12) => "RH",
        (0x4000, 0x10) => "CAH",
        (0x4000, 0x14) => "EEN",
        (0x4000, 0x1c) => "SHCC",
        (0x4000, 0x1d) => "SHCM",
        (0x4040, 7) => "RNSR",
        (0x4040, 4) => "RSSH",
        (0x4040, 6) => "RHLS",
        (0x4040, 8..=31) if word % 4 == 0 => "RSDT",
        (0x4040, 8..=31) => "RSID",
        (0x4050, 4) => "NASx",
        (0x4050, 5) => "NASy",
        (0x4050, 8) => "NTSx",
        (0x4050, 9) => "NTSy",
        (0x4050, 10) => "NTSz",
        (0x4050, 11) => "NTSw",
        (0x4050, 12) => "NTGT",
        (0x4050, 13..=15) => "NTGI",
        (0x4050, 0x10) => "NRDx",
        (0x4050, 0x11) => "NRDy",
        (0x4050, 0x14) => "NRVx",
        (0x4050, 0x15) => "NRVy",
        (0x4050, 0x18) => "NAHT",
        (0x4050, 0x1a) => "NAHF",
        (0x4050, 0x1c) => "NRHT",
        (0x4050, 0x1e) => "NRHF",
        (0x1001 | 0x1002, _) => {
            return Some(format!(
                "CS{}.{}",
                word / 4,
                ["X", "Y", "Z", "W"][usize::from(word % 4)]
            ));
        }
        _ => return None,
    };
    Some(name.to_owned())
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
