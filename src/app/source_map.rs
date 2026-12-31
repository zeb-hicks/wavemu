use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct LabelledJump {
    pub(super) source_line: usize,
    pub(super) source_offset: usize,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MappedWord {
    pub(super) location: CodeAddress,
    pub(super) source: Range<usize>,
    pub(super) source_parts: Vec<Range<usize>>,
    pub(super) dim_link: bool,
    pub(super) generated: bool,
}

/// Map only words which were actually written by the loader and have source provenance.
pub(super) fn loaded_word_map(
    source: &str,
    program: &waveasm::AssembledProgram,
    regions: &[Option<CodeRegion>],
    private_code_end: u16,
) -> Result<Vec<MappedWord>, String> {
    let mut result = Vec::new();
    let mut digits = Vec::new();
    let mut in_memory = false;
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with(".memory") {
            in_memory = true;
        } else if trimmed.starts_with(".code") || trimmed.starts_with(".bank") {
            in_memory = false;
        } else if in_memory {
            let content = line.split(';').next().unwrap_or_default();
            digits.extend(
                content
                    .char_indices()
                    .filter_map(|(i, c)| c.is_ascii_hexdigit().then_some(offset + i)),
            );
        }
        offset += line.len();
    }
    for (address, word) in digits
        .chunks_exact(4)
        .enumerate()
        .take(program.memory.len())
    {
        if address >= usize::from(super::CODE_START)
            && address < usize::from(super::CODE_START) + program.code.len()
        {
            continue;
        }
        let mut parts: Vec<Range<usize>> = Vec::new();
        for &digit in word {
            if let Some(previous) = parts.last_mut() {
                if !source[previous.end..digit].contains('\n') {
                    previous.end = digit + 1;
                    continue;
                }
            }
            parts.push(digit..digit + 1);
        }
        result.push(MappedWord {
            location: CodeAddress {
                region: CodeRegion::Private,
                address: address as u16,
            },
            source: word[0]..word[3] + 1,
            source_parts: parts,
            dim_link: false,
            generated: false,
        });
    }

    let mut starts: BTreeMap<CodeRegion, BTreeMap<u16, usize>> = BTreeMap::new();
    for (&line, &address) in &program.source_map {
        let Some(region) = regions.get(line).copied().flatten() else {
            continue;
        };
        let Some(range) = source_line_range(source, line) else {
            continue;
        };
        let text = source[range]
            .split([';', '#'])
            .next()
            .unwrap_or_default()
            .trim();
        if text.is_empty() || (text.starts_with(':') && !text.contains(char::is_whitespace)) {
            continue;
        }
        starts.entry(region).or_default().insert(address, line);
    }
    for (region, entries) in starts {
        let end = match region {
            CodeRegion::Private => private_code_end,
            CodeRegion::Bank(bank) => {
                crate::meivm2::MEM_PRIV_NVT_END
                    + program.banks.get(&bank).map_or(0, Vec::len) as u16
            }
        };
        for (&address, &line) in &entries {
            let next = entries
                .range((
                    std::ops::Bound::Excluded(address),
                    std::ops::Bound::Unbounded,
                ))
                .next()
                .map_or(end, |(&next, _)| next.min(end));
            let Some(source) = source_line_range(source, line) else {
                continue;
            };
            for word in address..next {
                result.push(MappedWord {
                    location: CodeAddress {
                        region,
                        address: word,
                    },
                    source: source.clone(),
                    source_parts: vec![source.clone()],
                    dim_link: false,
                    generated: false,
                });
            }
        }
    }
    let jumps = labelled_jumps(source, &program.source_map, regions)
        .into_iter()
        .filter(|jump| jump.switches_bank)
        .collect::<Vec<_>>();
    if !jumps.is_empty() {
        // Give each jump its own line so the assembler exposes its starting address.
        let mut normalized = String::with_capacity(source.len() + jumps.len());
        let mut previous = 0;
        for jump in &jumps {
            normalized.push_str(&source[previous..jump.source_offset]);
            normalized.push('\n');
            previous = jump.source_offset;
        }
        normalized.push_str(&source[previous..]);
        let rebuilt = waveasm::assemble(&normalized)
            .map_err(|error| format!("Cannot map generated bank jumps: {error}"))?;
        if rebuilt.code != program.code
            || rebuilt.banks != program.banks
            || rebuilt.memory != program.memory
        {
            return Err(
                "Cannot map generated bank jumps: normalized assembly changed the program.".into(),
            );
        }
        let mut generated = BTreeMap::<CodeAddress, Vec<Range<usize>>>::new();
        let mut jump_sources = BTreeSet::new();
        for (index, jump) in jumps.iter().enumerate() {
            let line = jump.source_line + index + 1;
            let address = *rebuilt
                .source_map
                .get(&line)
                .ok_or_else(|| format!("Cannot map bank jump on line {}.", jump.source_line + 1))?;
            let region = regions[jump.source_line]
                .ok_or_else(|| format!("Cannot map bank jump on line {}.", jump.source_line + 1))?;
            let words = if jump.conditional { 12 } else { 5 };
            let range = source_line_range(source, jump.source_line)
                .ok_or_else(|| format!("Cannot map bank jump on line {}.", jump.source_line + 1))?;
            let code = match region {
                CodeRegion::Private => &program.code,
                CodeRegion::Bank(bank) => program.banks.get(&bank).ok_or_else(|| {
                    format!("Cannot map bank jump on line {}.", jump.source_line + 1)
                })?,
            };
            let base = match region {
                CodeRegion::Private => super::CODE_START,
                CodeRegion::Bank(_) => crate::meivm2::MEM_PRIV_NVT_END,
            };
            let offset = address.checked_sub(base).ok_or_else(|| {
                format!(
                    "Invalid bank jump address on line {}.",
                    jump.source_line + 1
                )
            })? as usize;
            let entry = offset + if jump.conditional { 7 } else { 0 };
            if code.get(entry..entry + 2) != Some(&[0xff16, private_code_end])
                || offset + words > code.len()
            {
                return Err(format!(
                    "Unexpected bank jump layout on line {}.",
                    jump.source_line + 1
                ));
            }
            for address in address..address + words as u16 {
                generated
                    .entry(CodeAddress { region, address })
                    .or_default()
                    .push(range.clone());
            }
            jump_sources.insert((range.start, range.end));
        }
        let shared_sources = jump_sources
            .into_iter()
            .map(|(start, end)| start..end)
            .collect::<Vec<_>>();
        for address in private_code_end..private_code_end + 9 {
            generated.insert(
                CodeAddress {
                    region: CodeRegion::Private,
                    address,
                },
                shared_sources.clone(),
            );
        }
        result.retain(|word| !generated.contains_key(&word.location));
        result.extend(
            generated
                .into_iter()
                .map(|(location, source_parts)| MappedWord {
                    location,
                    source: source_parts[0].clone(),
                    source_parts,
                    dim_link: false,
                    generated: true,
                }),
        );
    }
    let line_starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect::<Vec<_>>();
    result.sort_by_key(|word| word.location);
    let mut previous: Option<(CodeAddress, usize)> = None;
    let mut dimmed = false;
    for word in &mut result {
        let line = line_starts.partition_point(|&start| start <= word.source.start) - 1;
        if let Some((location, previous_line)) = previous {
            if location.region != word.location.region
                || location.address.checked_add(1) != Some(word.location.address)
            {
                dimmed = false;
            } else if line != previous_line {
                dimmed = !dimmed;
            }
        }
        word.dim_link = dimmed;
        previous = Some((word.location, line));
    }
    Ok(result)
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

    let mut line_offset = 0;
    for (line_number, source_line) in source.split_inclusive('\n').enumerate() {
        let current_offset = line_offset;
        line_offset += source_line.len();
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

        let mut parts = Vec::new();
        let mut start = None;
        for (index, character) in statement.char_indices() {
            if character.is_whitespace() || character == ',' || character == ':' {
                if let Some(begin) = start.take() {
                    parts.push((begin, &statement[begin..index]));
                }
                if character == ':' {
                    start = Some(index);
                }
            } else if start.is_none() {
                start = Some(index);
            }
        }
        if let Some(begin) = start {
            parts.push((begin, &statement[begin..]));
        }
        for (index, &(offset, instruction)) in parts.iter().enumerate() {
            let (conditional, target_offset) = match instruction.to_ascii_lowercase().as_str() {
                "jmp" | "jump" => (false, 1),
                "je" | "jeq" | "jc" | "jcp" | "jne" | "jnc" | "jcc" => (true, 2),
                _ => continue,
            };
            if let Some(label) = parts
                .get(index + target_offset)
                .and_then(|(_, target)| target.strip_prefix(':'))
            {
                let statement_offset = statement.as_ptr() as usize - source_line.as_ptr() as usize;
                references.push((
                    line_number,
                    current_offset + statement_offset + offset,
                    label.to_owned(),
                    conditional,
                ));
            }
        }
    }

    let mut jumps = references
        .into_iter()
        .filter_map(|(source_line, source_offset, target_label, conditional)| {
            source_map.get(&source_line)?;
            let target_line = *labels.get(&target_label)?;
            let source_region = regions.get(source_line).copied().flatten()?;
            let target_region = regions.get(target_line).copied().flatten()?;
            Some(LabelledJump {
                source_line,
                source_offset,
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

/// Lines directly above `line` that only declare labels, nearest first. Blank and comment
/// lines between them are skipped. These label the same address as `line`.
pub(super) fn label_lines_above(source: &str, line: usize) -> Vec<usize> {
    let lines = source.lines().collect::<Vec<_>>();
    let mut labels = Vec::new();
    for index in (0..line.min(lines.len())).rev() {
        let text = lines[index]
            .split([';', '#'])
            .next()
            .unwrap_or_default()
            .trim();
        if text.is_empty() {
            continue;
        }
        if text.split_whitespace().all(|word| word.starts_with(':')) {
            labels.push(index);
        } else {
            break;
        }
    }
    labels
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

#[cfg(test)]
mod label_tests {
    use super::label_lines_above;

    #[test]
    fn finds_stacked_label_only_lines_above_an_instruction() {
        let source = ".code\nnop\n:a\n; note\n:b\n\nnop\n";
        assert_eq!(label_lines_above(source, 6), vec![4, 2]);
        assert!(label_lines_above(source, 1).is_empty());
    }
}
