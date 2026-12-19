// Coordinate and whitespace semantics from src/shared/source-metrics.ts.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TextMetrics {
    pub raw_units: usize,
    pub normalized_units: usize,
    pub utf8_bytes: usize,
    pub breaks: usize,
    pub non_whitespace_units: usize,
    pub first_unit: Option<u16>,
    pub last_unit: Option<u16>,
}

pub(crate) const CR: u16 = b'\r' as u16;
pub(crate) const LF: u16 = b'\n' as u16;

pub(crate) fn surrogate_pair(left: u16, right: u16) -> bool {
    matches!(left, 0xd800..=0xdbff) && matches!(right, 0xdc00..=0xdfff)
}

impl TextMetrics {
    pub(crate) fn scan(units: &[u16]) -> Self {
        let mut metrics = Self::default();
        for &unit in units {
            metrics.push(unit);
        }
        metrics
    }

    pub(crate) fn push(&mut self, unit: u16) {
        let crlf = self.last_unit == Some(CR) && unit == LF;
        self.raw_units += 1;
        self.normalized_units += usize::from(!crlf);
        self.breaks += usize::from(unit == CR || (unit == LF && !crlf));
        self.utf8_bytes += match unit {
            0..=0x7f => 1,
            0x80..=0x7ff => 2,
            _ if self
                .last_unit
                .is_some_and(|left| surrogate_pair(left, unit)) =>
            {
                1
            }
            _ => 3,
        };
        // ECMAScript WhiteSpace and LineTerminator, including BOM and excluding NEL.
        self.non_whitespace_units += usize::from(!matches!(
            unit,
            0x0009..=0x000d | 0x0020 | 0x00a0 | 0x1680 | 0x2000..=0x200a
                | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
        ));
        self.first_unit.get_or_insert(unit);
        self.last_unit = Some(unit);
    }

    pub(crate) fn then(self, right: Self) -> Self {
        let (Some(left_end), Some(right_start)) = (self.last_unit, right.first_unit) else {
            return if self.raw_units == 0 { right } else { self };
        };
        let crlf = usize::from(left_end == CR && right_start == LF);
        let pair = usize::from(surrogate_pair(left_end, right_start));
        Self {
            raw_units: self.raw_units + right.raw_units,
            normalized_units: self.normalized_units + right.normalized_units - crlf,
            utf8_bytes: self.utf8_bytes + right.utf8_bytes - 2 * pair,
            breaks: self.breaks + right.breaks - crlf,
            non_whitespace_units: self.non_whitespace_units + right.non_whitespace_units,
            first_unit: self.first_unit,
            last_unit: right.last_unit,
        }
    }
}
