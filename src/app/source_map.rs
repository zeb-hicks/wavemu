use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct LabelledJump {
    pub(super) source_line: usize,
    pub(super) target_line: usize,
    pub(super) conditional: bool,
    pub(super) lane: usize,
}

pub(super) fn breakpoint_addresses_for_ranges(
    source: &str,
    ranges: &[Range<usize>],
    source_map: &BTreeMap<usize, u16>,
) -> BTreeSet<u16> {
    ranges
        .iter()
        .filter_map(|range| {
            let offset = range.start.min(source.len());
            let line = source.as_bytes()[..offset]
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count();
            source_map.get(&line).copied()
        })
        .collect()
}

pub(super) fn source_line_for_address(
    source_map: &BTreeMap<usize, u16>,
    address: u16,
) -> Option<usize> {
    source_map
        .iter()
        .filter_map(|(&line, &mapped_address)| {
            (mapped_address <= address).then_some((mapped_address, line))
        })
        .max()
        .map(|(_, line)| line)
}

pub(super) fn labelled_jumps(source: &str, source_map: &BTreeMap<usize, u16>) -> Vec<LabelledJump> {
    let mut in_code = true;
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

        if let Some(section) = line.strip_prefix('.') {
            let mut section_parts = section.split_whitespace();
            match section_parts
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "code" => in_code = true,
                "memory" => in_code = false,
                _ => {}
            }
        }
        if !in_code {
            continue;
        }

        let mut statement = line;
        while let Some(label) = statement.strip_prefix(':') {
            let label_end = label
                .find(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                .unwrap_or(label.len());
            if label_end == 0 {
                break;
            }
            labels.insert(label[..label_end].to_owned(), line_number);
            statement = label[label_end..].trim_start();
        }

        let mut parts = statement
            .split(|character: char| character.is_whitespace() || character == ',')
            .filter(|part| !part.is_empty());
        let instruction = parts.next().unwrap_or_default().to_ascii_lowercase();
        let (conditional, target_index) = match instruction.as_str() {
            "jmp" | "jump" => (false, 0),
            "je" | "jeq" | "jc" | "jcp" | "jne" | "jnc" | "jcc" => (true, 1),
            _ => continue,
        };
        let Some(target) = parts.nth(target_index) else {
            continue;
        };
        let Some(label) = target.strip_prefix(':') else {
            continue;
        };
        references.push((line_number, label.to_owned(), conditional));
    }

    let mut jumps = references
        .into_iter()
        .filter_map(|(source_line, target_label, conditional)| {
            source_map.get(&source_line)?;
            let target_line = *labels.get(&target_label)?;
            Some(LabelledJump {
                source_line,
                target_line,
                conditional,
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
