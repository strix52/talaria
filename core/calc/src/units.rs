//! Offline unit conversion for the launcher's calculator.
//!
//! Parses `<expr> <unit> to|in <unit>` and converts within a single physical
//! kind (length, mass, temperature, US liquid volume, area, speed, time, data
//! size). Returns `None` for anything that is not a clear conversion so
//! ordinary launcher searches stay untouched.

use crate::{
    Calculation, LINE_SEPARATOR, MAX_QUERY_LEN, PARAGRAPH_SEPARATOR, eval_value, format_display,
    format_raw, vulgar_fraction,
};

/// Maximum length of a single unit name or alias (e.g. `kilometers per hour`).
const MAX_UNIT_LEN: usize = 32;

/// Exact defined conversion factors.
/// Length base: nanometer (nm). Every metric and imperial unit is an exact
/// integer in `f64`, avoiding `1 / 1e-9` float drift.
const INCH_NM: f64 = 25_400_000.0;
const FOOT_NM: f64 = 304_800_000.0;
const YARD_NM: f64 = 914_400_000.0;
const MILE_NM: f64 = 1_609_344_000_000.0;
const NAUTICAL_MILE_NM: f64 = 1_852_000_000_000.0;

const INCH_M: f64 = 0.0254;
const FOOT_M: f64 = 0.3048;
const YARD_M: f64 = 0.9144;
const MILE_M: f64 = 1609.344;
const NAUTICAL_MILE_M: f64 = 1852.0;

/// Mass base: microgram (µg). Exact in `f64` for all metric and avoirdupois units.
const POUND_UG: f64 = 453_592_370.0;

const US_GALLON_L: f64 = 3.785411784;

/// Time base: nanosecond (ns). Exact in `f64` through a 365-day year.
const SECOND_NS: f64 = 1_000_000_000.0;
const DAY_NS: f64 = 86_400.0 * SECOND_NS;

const KIB: f64 = 1024.0;
const MIB: f64 = KIB * KIB;
const GIB: f64 = MIB * KIB;
const TIB: f64 = GIB * KIB;
const PIB: f64 = TIB * KIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Length,
    Mass,
    Temperature,
    Volume,
    Area,
    Speed,
    Time,
    DataSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TempScale {
    Celsius,
    Fahrenheit,
    Kelvin,
}

#[derive(Debug, Clone, Copy)]
enum Conversion {
    /// Multiplier to convert a value in this unit into its kind's base unit.
    Linear(f64),
    Temp(TempScale),
}

#[derive(Debug, Clone, Copy)]
struct Unit {
    kind: Kind,
    symbol: &'static str,
    conv: Conversion,
}

impl Unit {
    const fn linear(kind: Kind, symbol: &'static str, factor: f64) -> Self {
        Self {
            kind,
            symbol,
            conv: Conversion::Linear(factor),
        }
    }

    const fn temp(symbol: &'static str, scale: TempScale) -> Self {
        Self {
            kind: Kind::Temperature,
            symbol,
            conv: Conversion::Temp(scale),
        }
    }
}

/// Try to evaluate a unit conversion query. Returns `None` if the input is not
/// a valid conversion or if the units belong to different kinds.
pub(crate) fn try_convert(input: &str) -> Option<Calculation> {
    let s = input.trim();
    if s.is_empty() || s.len() > MAX_QUERY_LEN {
        return None;
    }
    if s.chars()
        .any(|c| matches!(c, '\n' | '\r' | LINE_SEPARATOR | PARAGRAPH_SEPARATOR))
    {
        return None;
    }

    let mut words = word_spans(s);
    // The connector (`to` or `in`) can never be the first word.
    words.next()?;

    for (start, end) in words {
        let word = &s[start..end];
        if !word.eq_ignore_ascii_case("to") && !word.eq_ignore_ascii_case("in") {
            continue;
        }
        let lhs = s[..start].trim_end();
        let rhs = s[end..].trim_start();
        if lhs.is_empty() || rhs.is_empty() {
            continue;
        }
        let Some(to_unit) = parse_unit(rhs) else {
            continue;
        };
        let Some((value, from_unit)) = split_lhs(lhs, to_unit.kind) else {
            continue;
        };
        let converted = convert_value(value, from_unit, to_unit)?;
        let converted = if converted == 0.0 { 0.0 } else { converted };
        return Some(Calculation {
            display: format!("{} {}", format_display(converted), to_unit.symbol),
            raw: format_raw(converted),
            value: converted,
        });
    }
    None
}

/// Split `<expr><unit>` into an evaluated value and a source unit of
/// `expected_kind`. Tries longer multi-word units first so `fl oz` wins over
/// `oz` and `sq ft` wins over `ft`.
fn split_lhs(lhs: &str, expected_kind: Kind) -> Option<(f64, Unit)> {
    let spans: Vec<(usize, usize)> = word_spans(lhs).collect();
    if spans.is_empty() {
        return None;
    }

    let max_words = spans.len().min(3);
    for word_count in (1..=max_words).rev() {
        let (first_start, first_end) = spans[spans.len() - word_count];

        // Whitespace-separated unit: `72 F`, `(2+3) ft`, `10 fl oz`.
        if first_start > 0 {
            let expr_part = lhs[..first_start].trim_end();
            let unit_part = &lhs[first_start..];
            if let Some(unit) = parse_unit(unit_part)
                && unit.kind == expected_kind
                && let Ok(val) = eval_value(expr_part)
            {
                return Some((val, unit));
            }
        }

        // Glued unit inside the first word of the candidate suffix:
        // `10kg`, `-40c`, `72°F`, `(2+3)ft`, `10m^2`, `10fl oz`.
        let word = &lhs[first_start..first_end];
        let mut prev: Option<char> = None;
        for (rel_idx, curr) in word.char_indices() {
            if let Some(p) = prev
                && can_end_glued_expr(p)
                && can_start_glued_unit(curr)
            {
                let split = first_start + rel_idx;
                let expr_part = &lhs[..split];
                let unit_part = &lhs[split..];
                if let Some(unit) = parse_unit(unit_part)
                    && unit.kind == expected_kind
                    && let Ok(val) = eval_value(expr_part)
                {
                    return Some((val, unit));
                }
            }
            prev = Some(curr);
        }
    }
    None
}

fn can_end_glued_expr(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, ')' | '!' | '%') || vulgar_fraction(c).is_some()
}

fn can_start_glued_unit(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '°' | 'µ' | 'μ')
}

/// Byte spans `(start, end)` of whitespace-separated words in `s`.
fn word_spans(s: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut chars = s.char_indices().peekable();
    std::iter::from_fn(move || {
        while let Some(&(_, c)) = chars.peek() {
            if c.is_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        let (start, _) = chars.next()?;
        let mut end = s.len();
        while let Some(&(i, c)) = chars.peek() {
            if c.is_whitespace() {
                end = i;
                break;
            }
            chars.next();
        }
        Some((start, end))
    })
}

fn convert_value(value: f64, from: Unit, to: Unit) -> Option<f64> {
    if from.kind != to.kind {
        return None;
    }
    let out = match (from.conv, to.conv) {
        (Conversion::Linear(a), Conversion::Linear(b)) => {
            if a == b {
                value
            } else {
                value * a / b
            }
        }
        (Conversion::Temp(a), Conversion::Temp(b)) => convert_temp(value, a, b),
        _ => return None,
    };
    out.is_finite().then_some(out)
}

fn convert_temp(value: f64, from: TempScale, to: TempScale) -> f64 {
    match (from, to) {
        (a, b) if a == b => value,
        (TempScale::Celsius, TempScale::Fahrenheit) => value * 9.0 / 5.0 + 32.0,
        (TempScale::Fahrenheit, TempScale::Celsius) => (value - 32.0) * 5.0 / 9.0,
        (TempScale::Celsius, TempScale::Kelvin) => value + 273.15,
        (TempScale::Kelvin, TempScale::Celsius) => value - 273.15,
        (TempScale::Fahrenheit, TempScale::Kelvin) => (value - 32.0) * 5.0 / 9.0 + 273.15,
        (TempScale::Kelvin, TempScale::Fahrenheit) => (value - 273.15) * 9.0 / 5.0 + 32.0,
        _ => unreachable!(),
    }
}

fn parse_unit(raw: &str) -> Option<Unit> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_UNIT_LEN {
        return None;
    }

    // Case-sensitive data-size abbreviations so `MB` vs `Mb` and `B` vs `b`
    // stay distinct.
    if let Some(unit) = parse_case_sensitive_data_unit(trimmed) {
        return Some(unit);
    }

    // Collapse internal whitespace and lowercase for unambiguous units.
    let key = normalize_unit_key(trimmed);
    parse_unit_lower(&key)
}

fn normalize_unit_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, part) in s.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        for c in part.chars() {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn parse_case_sensitive_data_unit(s: &str) -> Option<Unit> {
    Some(match s {
        // Bytes (decimal SI)
        "B" => Unit::linear(Kind::DataSize, "B", 1.0),
        "KB" | "kB" => Unit::linear(Kind::DataSize, "KB", 1e3),
        "MB" | "mB" => Unit::linear(Kind::DataSize, "MB", 1e6),
        "GB" | "gB" => Unit::linear(Kind::DataSize, "GB", 1e9),
        "TB" | "tB" => Unit::linear(Kind::DataSize, "TB", 1e12),
        "PB" | "pB" => Unit::linear(Kind::DataSize, "PB", 1e15),
        // Bytes (binary IEC)
        "KiB" | "kiB" => Unit::linear(Kind::DataSize, "KiB", KIB),
        "MiB" | "miB" => Unit::linear(Kind::DataSize, "MiB", MIB),
        "GiB" | "giB" => Unit::linear(Kind::DataSize, "GiB", GIB),
        "TiB" | "tiB" => Unit::linear(Kind::DataSize, "TiB", TIB),
        "PiB" | "piB" => Unit::linear(Kind::DataSize, "PiB", PIB),
        // Bits (decimal SI)
        "b" => Unit::linear(Kind::DataSize, "b", 0.125),
        "Kb" => Unit::linear(Kind::DataSize, "Kb", 1e3 * 0.125),
        "Mb" => Unit::linear(Kind::DataSize, "Mb", 1e6 * 0.125),
        "Gb" => Unit::linear(Kind::DataSize, "Gb", 1e9 * 0.125),
        "Tb" => Unit::linear(Kind::DataSize, "Tb", 1e12 * 0.125),
        "Pb" => Unit::linear(Kind::DataSize, "Pb", 1e15 * 0.125),
        // Bits (binary IEC)
        "Kib" => Unit::linear(Kind::DataSize, "Kib", KIB * 0.125),
        "Mib" => Unit::linear(Kind::DataSize, "Mib", MIB * 0.125),
        "Gib" => Unit::linear(Kind::DataSize, "Gib", GIB * 0.125),
        "Tib" => Unit::linear(Kind::DataSize, "Tib", TIB * 0.125),
        "Pib" => Unit::linear(Kind::DataSize, "Pib", PIB * 0.125),
        _ => return None,
    })
}

fn parse_unit_lower(s: &str) -> Option<Unit> {
    Some(match s {
        // --- Length (base: nanometer) ---
        "nm" | "nanometer" | "nanometers" | "nanometre" | "nanometres" => {
            Unit::linear(Kind::Length, "nm", 1.0)
        }
        "um" | "µm" | "μm" | "micrometer" | "micrometers" | "micrometre" | "micrometres"
        | "micron" | "microns" => Unit::linear(Kind::Length, "µm", 1e3),
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => {
            Unit::linear(Kind::Length, "mm", 1e6)
        }
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => {
            Unit::linear(Kind::Length, "cm", 1e7)
        }
        "dm" | "decimeter" | "decimeters" | "decimetre" | "decimetres" => {
            Unit::linear(Kind::Length, "dm", 1e8)
        }
        "m" | "meter" | "meters" | "metre" | "metres" => Unit::linear(Kind::Length, "m", 1e9),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => {
            Unit::linear(Kind::Length, "km", 1e12)
        }
        "in" | "inch" | "inches" => Unit::linear(Kind::Length, "in", INCH_NM),
        "ft" | "foot" | "feet" => Unit::linear(Kind::Length, "ft", FOOT_NM),
        "yd" | "yds" | "yard" | "yards" => Unit::linear(Kind::Length, "yd", YARD_NM),
        "mi" | "mile" | "miles" => Unit::linear(Kind::Length, "mi", MILE_NM),
        "nmi" | "nautical mile" | "nautical miles" => {
            Unit::linear(Kind::Length, "nmi", NAUTICAL_MILE_NM)
        }

        // --- Mass (base: microgram) ---
        "ug" | "µg" | "μg" | "mcg" | "microgram" | "micrograms" => {
            Unit::linear(Kind::Mass, "µg", 1.0)
        }
        "mg" | "milligram" | "milligrams" => Unit::linear(Kind::Mass, "mg", 1e3),
        "g" | "gram" | "grams" => Unit::linear(Kind::Mass, "g", 1e6),
        "kg" | "kgs" | "kilogram" | "kilograms" | "kilo" | "kilos" => {
            Unit::linear(Kind::Mass, "kg", 1e9)
        }
        "t" | "tonne" | "tonnes" | "metric ton" | "metric tons" => {
            Unit::linear(Kind::Mass, "t", 1e12)
        }
        "oz" | "ounce" | "ounces" => Unit::linear(Kind::Mass, "oz", POUND_UG / 16.0),
        "lb" | "lbs" | "pound" | "pounds" => Unit::linear(Kind::Mass, "lb", POUND_UG),
        "st" | "stone" | "stones" => Unit::linear(Kind::Mass, "st", POUND_UG * 14.0),
        "ton" | "tons" | "short ton" | "short tons" | "us ton" | "us tons" => {
            Unit::linear(Kind::Mass, "ton", POUND_UG * 2000.0)
        }

        // --- Temperature ---
        "c" | "°c" | "degc" | "deg c" | "celsius" | "centigrade" | "degree celsius"
        | "degrees celsius" => Unit::temp("°C", TempScale::Celsius),
        "f" | "°f" | "degf" | "deg f" | "fahrenheit" | "degree fahrenheit"
        | "degrees fahrenheit" => Unit::temp("°F", TempScale::Fahrenheit),
        "k" | "kelvin" | "kelvins" => Unit::temp("K", TempScale::Kelvin),

        // --- Volume (base: liter, US liquid customary) ---
        "ml" | "milliliter" | "milliliters" | "millilitre" | "millilitres" | "cc" | "cm3"
        | "cm^3" | "cm³" | "cubic cm" | "cubic centimeter" | "cubic centimeters"
        | "cubic centimetre" | "cubic centimetres" => Unit::linear(Kind::Volume, "mL", 1e-3),
        "l" | "liter" | "liters" | "litre" | "litres" => Unit::linear(Kind::Volume, "L", 1.0),
        "m3" | "m^3" | "m³" | "cubic m" | "cubic meter" | "cubic meters" | "cubic metre"
        | "cubic metres" => Unit::linear(Kind::Volume, "m³", 1000.0),
        "tsp" | "teaspoon" | "teaspoons" => Unit::linear(Kind::Volume, "tsp", US_GALLON_L / 768.0),
        "tbsp" | "tablespoon" | "tablespoons" => {
            Unit::linear(Kind::Volume, "tbsp", US_GALLON_L / 256.0)
        }
        "fl oz" | "floz" | "fl. oz." | "fluid ounce" | "fluid ounces" => {
            Unit::linear(Kind::Volume, "fl oz", US_GALLON_L / 128.0)
        }
        "cup" | "cups" => Unit::linear(Kind::Volume, "cup", US_GALLON_L / 16.0),
        "pt" | "pint" | "pints" => Unit::linear(Kind::Volume, "pt", US_GALLON_L / 8.0),
        "qt" | "quart" | "quarts" => Unit::linear(Kind::Volume, "qt", US_GALLON_L / 4.0),
        "gal" | "gallon" | "gallons" | "us gal" | "us gallon" | "us gallons" => {
            Unit::linear(Kind::Volume, "gal", US_GALLON_L)
        }
        "in3" | "in^3" | "in³" | "cu in" | "cubic in" | "cubic inch" | "cubic inches" => {
            Unit::linear(Kind::Volume, "in³", INCH_M * INCH_M * INCH_M * 1000.0)
        }
        "ft3" | "ft^3" | "ft³" | "cu ft" | "cubic ft" | "cubic foot" | "cubic feet" => {
            Unit::linear(Kind::Volume, "ft³", FOOT_M * FOOT_M * FOOT_M * 1000.0)
        }

        // --- Area (base: square meter) ---
        "mm2" | "mm^2" | "mm²" | "sq mm" | "square mm" | "square millimeter"
        | "square millimeters" | "square millimetre" | "square millimetres" => {
            Unit::linear(Kind::Area, "mm²", 1e-6)
        }
        "cm2" | "cm^2" | "cm²" | "sq cm" | "square cm" | "square centimeter"
        | "square centimeters" | "square centimetre" | "square centimetres" => {
            Unit::linear(Kind::Area, "cm²", 1e-4)
        }
        "m2" | "m^2" | "m²" | "sqm" | "sq m" | "square m" | "square meter" | "square meters"
        | "square metre" | "square metres" => Unit::linear(Kind::Area, "m²", 1.0),
        "ha" | "hectare" | "hectares" => Unit::linear(Kind::Area, "ha", 10_000.0),
        "km2" | "km^2" | "km²" | "sq km" | "square km" | "square kilometer"
        | "square kilometers" | "square kilometre" | "square kilometres" => {
            Unit::linear(Kind::Area, "km²", 1e6)
        }
        "in2" | "in^2" | "in²" | "sq in" | "square in" | "square inch" | "square inches" => {
            Unit::linear(Kind::Area, "in²", INCH_M * INCH_M)
        }
        "ft2" | "ft^2" | "ft²" | "sqft" | "sq ft" | "square ft" | "square foot" | "square feet" => {
            Unit::linear(Kind::Area, "ft²", FOOT_M * FOOT_M)
        }
        "yd2" | "yd^2" | "yd²" | "sq yd" | "square yd" | "square yard" | "square yards" => {
            Unit::linear(Kind::Area, "yd²", YARD_M * YARD_M)
        }
        "ac" | "acre" | "acres" => Unit::linear(Kind::Area, "ac", 43_560.0 * FOOT_M * FOOT_M),
        "mi2" | "mi^2" | "mi²" | "sq mi" | "square mi" | "square mile" | "square miles" => {
            Unit::linear(Kind::Area, "mi²", MILE_M * MILE_M)
        }

        // --- Speed (base: meters per second) ---
        "m/s" | "mps" | "meter per second" | "meters per second" | "metre per second"
        | "metres per second" => Unit::linear(Kind::Speed, "m/s", 1.0),
        "km/h"
        | "kph"
        | "kmh"
        | "kmph"
        | "kilometer per hour"
        | "kilometers per hour"
        | "kilometre per hour"
        | "kilometres per hour" => Unit::linear(Kind::Speed, "km/h", 1000.0 / 3600.0),
        "mph" | "mi/h" | "mile per hour" | "miles per hour" => {
            Unit::linear(Kind::Speed, "mph", MILE_M / 3600.0)
        }
        "ft/s" | "fps" | "foot per second" | "feet per second" => {
            Unit::linear(Kind::Speed, "ft/s", FOOT_M)
        }
        "kn" | "kt" | "kts" | "knot" | "knots" => {
            Unit::linear(Kind::Speed, "kn", NAUTICAL_MILE_M / 3600.0)
        }

        // --- Time (base: nanosecond) ---
        "ns" | "nanosecond" | "nanoseconds" => Unit::linear(Kind::Time, "ns", 1.0),
        "us" | "µs" | "μs" | "microsecond" | "microseconds" => {
            Unit::linear(Kind::Time, "µs", 1e3)
        }
        "ms" | "millisecond" | "milliseconds" => Unit::linear(Kind::Time, "ms", 1e6),
        "s" | "sec" | "secs" | "second" | "seconds" => Unit::linear(Kind::Time, "s", SECOND_NS),
        "min" | "mins" | "minute" | "minutes" => Unit::linear(Kind::Time, "min", 60.0 * SECOND_NS),
        "h" | "hr" | "hrs" | "hour" | "hours" => Unit::linear(Kind::Time, "h", 3600.0 * SECOND_NS),
        "d" | "day" | "days" => Unit::linear(Kind::Time, "d", DAY_NS),
        "wk" | "wks" | "week" | "weeks" => Unit::linear(Kind::Time, "wk", DAY_NS * 7.0),
        "yr" | "yrs" | "year" | "years" => Unit::linear(Kind::Time, "yr", DAY_NS * 365.0),

        // --- Data size (base: byte; lowercase abbreviations default to bytes) ---
        "byte" | "bytes" => Unit::linear(Kind::DataSize, "B", 1.0),
        "kb" | "kilobyte" | "kilobytes" => Unit::linear(Kind::DataSize, "KB", 1e3),
        "mb" | "megabyte" | "megabytes" => Unit::linear(Kind::DataSize, "MB", 1e6),
        "gb" | "gigabyte" | "gigabytes" => Unit::linear(Kind::DataSize, "GB", 1e9),
        "tb" | "terabyte" | "terabytes" => Unit::linear(Kind::DataSize, "TB", 1e12),
        "pb" | "petabyte" | "petabytes" => Unit::linear(Kind::DataSize, "PB", 1e15),
        "kib" | "kibibyte" | "kibibytes" => Unit::linear(Kind::DataSize, "KiB", KIB),
        "mib" | "mebibyte" | "mebibytes" => Unit::linear(Kind::DataSize, "MiB", MIB),
        "gib" | "gibibyte" | "gibibytes" => Unit::linear(Kind::DataSize, "GiB", GIB),
        "tib" | "tebibyte" | "tebibytes" => Unit::linear(Kind::DataSize, "TiB", TIB),
        "pib" | "pebibyte" | "pebibytes" => Unit::linear(Kind::DataSize, "PiB", PIB),
        "bit" | "bits" => Unit::linear(Kind::DataSize, "b", 0.125),
        "kbit" | "kbits" | "kilobit" | "kilobits" => {
            Unit::linear(Kind::DataSize, "Kb", 1e3 * 0.125)
        }
        "mbit" | "mbits" | "megabit" | "megabits" => {
            Unit::linear(Kind::DataSize, "Mb", 1e6 * 0.125)
        }
        "gbit" | "gbits" | "gigabit" | "gigabits" => {
            Unit::linear(Kind::DataSize, "Gb", 1e9 * 0.125)
        }
        "tbit" | "tbits" | "terabit" | "terabits" => {
            Unit::linear(Kind::DataSize, "Tb", 1e12 * 0.125)
        }
        "pbit" | "pbits" | "petabit" | "petabits" => {
            Unit::linear(Kind::DataSize, "Pb", 1e15 * 0.125)
        }
        "kibit" | "kibits" | "kibibit" | "kibibits" => {
            Unit::linear(Kind::DataSize, "Kib", KIB * 0.125)
        }
        "mibit" | "mibits" | "mebibit" | "mebibits" => {
            Unit::linear(Kind::DataSize, "Mib", MIB * 0.125)
        }
        "gibit" | "gibits" | "gibibit" | "gibibits" => {
            Unit::linear(Kind::DataSize, "Gib", GIB * 0.125)
        }
        "tibit" | "tibits" | "tebibit" | "tebibits" => {
            Unit::linear(Kind::DataSize, "Tib", TIB * 0.125)
        }
        "pibit" | "pibits" | "pebibit" | "pebibits" => {
            Unit::linear(Kind::DataSize, "Pib", PIB * 0.125)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{eval, eval_query};

    fn conv(q: &str) -> String {
        eval_query(q)
            .unwrap_or_else(|| panic!("{q:?} should convert"))
            .display
    }

    fn conv_raw(q: &str) -> String {
        eval_query(q)
            .unwrap_or_else(|| panic!("{q:?} should convert"))
            .raw
    }

    #[test]
    fn length_exact_and_bidirectional() {
        assert_eq!(conv("1 in to cm"), "2.54 cm");
        assert_eq!(conv("2.54 cm to in"), "1 in");
        assert_eq!(conv("1 ft to cm"), "30.48 cm");
        assert_eq!(conv("1 yd to m"), "0.9144 m");
        assert_eq!(conv("1 mi to km"), "1.609344 km");
        assert_eq!(conv("5 km in miles"), "3.1068559612 mi");
        assert_eq!(conv("1 nmi to m"), "1,852 m");
        assert_eq!(conv("1000 mm to m"), "1 m");
        assert_eq!(conv("1 m to nm"), "1,000,000,000 nm");
        assert_eq!(conv("1000 um to mm"), "1 mm");
        assert_eq!(conv("10 in in cm"), "25.4 cm");
        assert_eq!(conv("25.4 cm in in"), "10 in");
    }

    #[test]
    fn mass_exact_and_bidirectional() {
        assert_eq!(conv("1 lb to kg"), "0.45359237 kg");
        assert_eq!(conv("0.45359237 kg to lb"), "1 lb");
        assert_eq!(conv("10kg to lb"), "22.0462262185 lb");
        assert_eq!(conv("16 oz to lb"), "1 lb");
        assert_eq!(conv("1 stone to pounds"), "14 lb");
        assert_eq!(conv("1 tonne to kg"), "1,000 kg");
        assert_eq!(conv("1 us ton to lb"), "2,000 lb");
        assert_eq!(conv("2500 mg to g"), "2.5 g");
    }

    #[test]
    fn temperature_offsets_and_negatives() {
        assert_eq!(conv("72 F to C"), "22.2222222222 °C");
        assert_eq!(conv("0 C to F"), "32 °F");
        assert_eq!(conv("32 F to C"), "0 °C");
        assert_eq!(conv("100 c to f"), "212 °F");
        assert_eq!(conv("212 f to c"), "100 °C");
        assert_eq!(conv("-40 c to f"), "-40 °F");
        assert_eq!(conv("-40 f to c"), "-40 °C");
        assert_eq!(conv("0 C to K"), "273.15 K");
        assert_eq!(conv("273.15 K to C"), "0 °C");
        assert_eq!(conv("32 °F to K"), "273.15 K");
        assert_eq!(conv("273.15 K to °F"), "32 °F");
        assert_eq!(conv("72°F to °C"), "22.2222222222 °C");
        assert_eq!(conv("-10 degrees celsius in fahrenheit"), "14 °F");
    }

    #[test]
    fn volume_us_customary_and_metric() {
        assert_eq!(conv("1 gal to L"), "3.785411784 L");
        assert_eq!(conv("3.785411784 L to gal"), "1 gal");
        assert_eq!(conv("1 gal to qt"), "4 qt");
        assert_eq!(conv("1 qt to pt"), "2 pt");
        assert_eq!(conv("1 pt to cups"), "2 cup");
        assert_eq!(conv("1 cup to fl oz"), "8 fl oz");
        assert_eq!(conv("1 tbsp to tsp"), "3 tsp");
        assert_eq!(conv("1000 mL to L"), "1 L");
        assert_eq!(conv("1 m^3 to L"), "1,000 L");
        assert_eq!(conv("231 in^3 to gal"), "1 gal");
        assert_eq!(conv("1 ft^3 to in^3"), "1,728 in³");
    }

    #[test]
    fn area_exact_and_bidirectional() {
        assert_eq!(conv("1 m^2 to cm^2"), "10,000 cm²");
        assert_eq!(conv("1 km^2 to ha"), "100 ha");
        assert_eq!(conv("1 ha to m^2"), "10,000 m²");
        assert_eq!(conv("1 ft^2 to in^2"), "144 in²");
        assert_eq!(conv("1 yd^2 to ft^2"), "9 ft²");
        assert_eq!(conv("1 acre to sq ft"), "43,560 ft²");
        assert_eq!(conv("640 acres to sq mi"), "1 mi²");
        assert_eq!(conv("10sqft to m2"), "0.9290304 m²");
    }

    #[test]
    fn speed_exact_and_bidirectional() {
        assert_eq!(conv("1 m/s to km/h"), "3.6 km/h");
        assert_eq!(conv("36 km/h to m/s"), "10 m/s");
        assert_eq!(conv("60 mph to km/h"), "96.56064 km/h");
        assert_eq!(conv("1 knot to km/h"), "1.852 km/h");
        assert_eq!(conv("10 ft/s to m/s"), "3.048 m/s");
        assert_eq!(
            conv("100 kilometers per hour in miles per hour"),
            "62.1371192237 mph"
        );
    }

    #[test]
    fn time_exact_and_bidirectional() {
        assert_eq!(conv("1 h to min"), "60 min");
        assert_eq!(conv("1 day to hours"), "24 h");
        assert_eq!(conv("1 week to days"), "7 d");
        assert_eq!(conv("1 yr to days"), "365 d");
        assert_eq!(conv("1500 ms to s"), "1.5 s");
        assert_eq!(conv("1 s to us"), "1,000,000 µs");
        assert_eq!(conv("1 us to ns"), "1,000 ns");
    }

    #[test]
    fn data_size_decimal_binary_and_bit_case() {
        // Decimal vs binary bytes
        assert_eq!(conv("1 KB to B"), "1,000 B");
        assert_eq!(conv("1 KiB to B"), "1,024 B");
        assert_eq!(conv("1 MB to KB"), "1,000 KB");
        assert_eq!(conv("1 MiB to KiB"), "1,024 KiB");
        assert_eq!(conv("1 GB to MB"), "1,000 MB");
        assert_eq!(conv("1 GiB to MiB"), "1,024 MiB");
        assert_eq!(conv("1 TB to GB"), "1,000 GB");
        assert_eq!(conv("1 TiB to GiB"), "1,024 GiB");
        assert_eq!(conv("1024 B to KiB"), "1 KiB");
        assert_eq!(conv("1 GiB to MB"), "1,073.741824 MB");

        // Bytes vs bits case sensitivity
        assert_eq!(conv("1 B to b"), "8 b");
        assert_eq!(conv("8 b to B"), "1 B");
        assert_eq!(conv("1 MB to Mb"), "8 Mb");
        assert_eq!(conv("8 Mb to MB"), "1 MB");
        assert_eq!(conv("100 Mb to MB"), "12.5 MB");
        assert_eq!(conv("1 GB to Gb"), "8 Gb");
        assert_eq!(conv("1 KiB to Kib"), "8 Kib");
        assert_eq!(conv("1 MiB to Mib"), "8 Mib");
        assert_eq!(conv("1 GiB to Gib"), "8 Gib");

        // Lowercase convenience for bytes and explicit bit words
        assert_eq!(conv("500 mb to gb"), "0.5 GB");
        assert_eq!(conv("100 megabits to megabytes"), "12.5 MB");
    }

    #[test]
    fn expressions_glued_units_and_raw_copy_format() {
        assert_eq!(conv("(2+3) ft to cm"), "152.4 cm");
        assert_eq!(conv("(2+3)ft to cm"), "152.4 cm");
        assert_eq!(conv("2 + 3 kg to g"), "5,000 g");
        assert_eq!(conv("1½ ft to in"), "18 in");
        assert_eq!(conv("1½ft to in"), "18 in");
        assert_eq!(conv("1,500 m to km"), "1.5 km");
        assert_eq!(conv("72 F to C =?"), "22.2222222222 °C");
        // Raw clipboard form is bare and re-parseable, matching math rows.
        assert_eq!(conv_raw("1 km to m"), "1000");
        assert_eq!(conv_raw("72 F to C"), "22.2222222222");
        assert!(eval(&conv_raw("1 km to m")).is_ok());
        // Direct eval (used by the :calc panel) also supports conversions.
        assert_eq!(eval("72 F to C").unwrap().display, "22.2222222222 °C");
    }

    #[test]
    fn refusals_and_cross_kind_return_none() {
        for q in [
            "f to c",
            "go to settings",
            "in to",
            "5 to 9",
            "10 in",
            "mp4 to mp3",
            "word to pdf",
            "5 kg to km",
            "10 L to kg",
            "72 F to km",
            "100 MB to m",
            "5 to cm",
            "5 kg to",
            "5 kg in",
            "e to f",
            "10\nm to cm",
            "1e308 km to nm",
            "",
            "   ",
        ] {
            assert!(eval_query(q).is_none(), "{q:?} must not convert");
        }
    }

    #[test]
    fn overlong_and_unicode_inputs_never_panic() {
        let long = format!("{} m to cm", "1".repeat(MAX_QUERY_LEN + 10));
        assert!(eval_query(&long).is_none());
        let nested = format!("{}1{} m to cm", "(".repeat(120), ")".repeat(120));
        assert!(eval_query(&nested).is_none());
        for weird in [
            "🔥🔥 to 💧💧",
            "10🔥 to m",
            "°F to °C",
            "10µm to mm",
            "10\u{a0}km\u{a0}to\u{a0}m",
        ] {
            let _ = eval_query(weird);
        }
        assert_eq!(conv("10µm to mm"), "0.01 mm");
        assert_eq!(conv("10\u{a0}km\u{a0}to\u{a0}m"), "10,000 m");
    }
}
