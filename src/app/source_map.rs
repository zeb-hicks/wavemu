use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct LabelledJump {
    pub(super) source_line: usize,
    pub(super) target_line: usize,
    pub(super) conditional: bool,
    pub(super) switches_bank: bool,
    pub(super) lane: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CodeRegion {
    Private,
    Bank(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CodeAddress {
    pub(super) region: CodeRegion,
    pub(super) address: u16,
}

pub(super) fn source_regions(source: &str) -> Result<Vec<Option<CodeRegion>>, String> {
    let mut current = Some(CodeRegion::Private);
    let mut regions = Vec::new();
    for (line_number, line) in source.lines().enumerate() {
        let line = line.split([';', '#']).next().unwrap_or_default();
        let mut section_start = None;
        for (index, _) in line.match_indices('.') {
            let rest = line[index + 1..].trim_start();
            let name = rest
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            if ["code", "memory", "bank"]
                .iter()
                .any(|section| name.eq_ignore_ascii_case(section))
            {
                if section_start.replace(index).is_some() || !line[..index].trim().is_empty() {
                    return Err(format!(
                        "Multiple source regions on line {} cannot be mapped; put section directives on their own lines.",
                        line_number + 1
                    ));
                }
            }
        }
        if let Some(dot) = section_start {
            let declaration = line[dot + 1..].trim_start();
            let name_end = declaration
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(declaration.len());
            let name = &declaration[..name_end];
            let rest = declaration[name_end..].trim_start();
            if name.eq_ignore_ascii_case("code") {
                current = Some(CodeRegion::Private);
            } else if name.eq_ignore_ascii_case("memory") {
                current = None;
            } else {
                let end = rest
                    .find(|c: char| !c.is_ascii_hexdigit() && c != '$')
                    .unwrap_or(rest.len());
                let number = &rest[..end];
                let bank = if let Some(hex) = number.strip_prefix('$') {
                    u16::from_str_radix(hex, 16)
                } else {
                    number.parse::<u16>()
                }
                .map_err(|_| format!("Cannot map bank declaration on line {}.", line_number + 1))?;
                if bank > 255 {
                    return Err(format!("Invalid bank on line {}.", line_number + 1));
                }
                current = Some(CodeRegion::Bank(0x10 + bank));
            }
        }
        regions.push(current);
    }
    Ok(regions)
}

pub(super) fn banked_breakpoint_addresses_for_ranges(
    source: &str,
    ranges: &[Range<usize>],
    source_map: &BTreeMap<usize, u16>,
    regions: &[Option<CodeRegion>],
) -> BTreeSet<CodeAddress> {
    ranges
        .iter()
        .filter_map(|range| {
            let line = source.as_bytes()[..range.start.min(source.len())]
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count();
            Some(CodeAddress {
                region: regions.get(line).copied().flatten()?,
                address: *source_map.get(&line)?,
            })
        })
        .collect()
}

pub(super) fn banked_source_line_for_address(
    source_map: &BTreeMap<usize, u16>,
    regions: &[Option<CodeRegion>],
    location: CodeAddress,
    end: u16,
) -> Option<usize> {
    if location.address >= end {
        return None;
    }
    source_map
        .iter()
        .filter_map(|(&line, &address)| {
            (regions.get(line).copied().flatten() == Some(location.region)
                && address <= location.address)
                .then_some((address, line))
        })
        .max()
        .map(|(_, line)| line)
}

pub(super) fn labelled_jumps(
    source: &str,
    source_map: &BTreeMap<usize, u16>,
    regions: &[Option<CodeRegion>],
) -> Vec<LabelledJump> {
    let mut labels = BTreeMap::new();
    let mut references = Vec::new();

    for (line_number, source_line) in source.lines().enumerate() {
        let line = source_line
            .split([';', '#'])
            .next()
            .unwrap_or_default()
            .trim();
        if line.is_empty() {
            continue;
        }

        if regions.get(line_number).copied().flatten().is_none() {
            continue;
        }

        let mut statement = line;
        if let Some(section) = statement.strip_prefix('.') {
            let section = section.trim_start();
            let name_end = section
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(section.len());
            let directive = &section[..name_end];
            let rest = section[name_end..].trim_start();
            statement = if directive.eq_ignore_ascii_case("bank") {
                rest.splitn(2, char::is_whitespace)
                    .nth(1)
                    .unwrap_or_default()
                    .trim_start()
            } else if directive.eq_ignore_ascii_case("code") {
                rest
            } else {
                continue;
            };
        }
        while let Some(label) = statement.strip_prefix(':') {
            let label_end = label
                .find(|character: char| !character.is_alphanumeric() && character != '_')
                .unwrap_or(label.len());
            if label_end == 0 {
                break;
            }
            labels.insert(label[..label_end].to_owned(), line_number);
            statement = label[label_end..].trim_start();
        }

        let parts = statement
            .split(|character: char| character.is_whitespace() || character == ',')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>();
        for (index, instruction) in parts.iter().enumerate() {
            let (conditional, target_offset) = match instruction.to_ascii_lowercase().as_str() {
                "jmp" | "jump" => (false, 1),
                "je" | "jeq" | "jc" | "jcp" | "jne" | "jnc" | "jcc" => (true, 2),
                _ => continue,
            };
            if let Some(label) = parts
                .get(index + target_offset)
                .and_then(|target| target.strip_prefix(':'))
            {
                references.push((line_number, label.to_owned(), conditional));
            }
        }
    }

    let mut jumps = references
        .into_iter()
        .filter_map(|(source_line, target_label, conditional)| {
            source_map.get(&source_line)?;
            let target_line = *labels.get(&target_label)?;
            let source_region = regions.get(source_line).copied().flatten()?;
            let target_region = regions.get(target_line).copied().flatten()?;
            Some(LabelledJump {
                source_line,
                target_line,
                conditional,
                switches_bank: matches!(target_region, CodeRegion::Bank(_))
                    && source_region != target_region,
                lane: 0,
            })
        })
        .collect::<Vec<_>>();

    let mut order = (0..jumps.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| {
        let jump = &jumps[index];
        (
            jump.source_line.min(jump.target_line),
            jump.source_line.max(jump.target_line),
        )
    });

    let mut lane_ends = Vec::new();
    for index in order {
        let jump = &mut jumps[index];
        let start = jump.source_line.min(jump.target_line);
        let end = jump.source_line.max(jump.target_line);
        let lane = lane_ends
            .iter()
            .position(|&lane_end| lane_end < start)
            .unwrap_or_else(|| {
                lane_ends.push(0);
                lane_ends.len() - 1
            });
        lane_ends[lane] = end;
        jump.lane = lane;
    }

    jumps
}

pub(super) fn source_line_range(source: &str, line: usize) -> Option<Range<usize>> {
    let mut start = 0;
    for _ in 0..line {
        start += source.get(start..)?.find('\n')? + 1;
    }

    let end = source
        .get(start..)?
        .find('\n')
        .map_or(source.len(), |newline| start + newline + 1);
    Some(start..end)
}
