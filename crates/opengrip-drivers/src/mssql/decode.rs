//! TDS values to `CellValue`.

use chrono::{
    DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike as _,
};
use opengrip_core::{CellValue, ColumnMeta};
use std::sync::Arc;
use tiberius::{Column, ColumnData, ColumnType, FromSql, Row};

pub(super) fn column_meta(column: &Column) -> ColumnMeta {
    ColumnMeta {
        name: column.name().to_string(),
        type_name: type_name(column.column_type()).to_string(),
        nullable: None,
    }
}

fn type_name(column_type: ColumnType) -> &'static str {
    use ColumnType as T;
    match column_type {
        T::Null => "null",
        T::Bit | T::Bitn => "bit",
        T::Int1 => "tinyint",
        T::Int2 => "smallint",
        T::Int4 | T::Intn => "int",
        T::Int8 => "bigint",
        T::Float4 => "real",
        T::Float8 | T::Floatn => "float",
        T::Money => "money",
        T::Money4 => "smallmoney",
        T::Datetime | T::Datetimen => "datetime",
        T::Datetime4 => "smalldatetime",
        T::Datetime2 => "datetime2",
        T::DatetimeOffsetn => "datetimeoffset",
        T::Daten => "date",
        T::Timen => "time",
        T::Decimaln => "decimal",
        T::Numericn => "numeric",
        T::Guid => "uniqueidentifier",
        T::BigVarBin => "varbinary",
        T::BigBinary => "binary",
        T::BigVarChar => "varchar",
        T::BigChar => "char",
        T::NVarchar => "nvarchar",
        T::NChar => "nchar",
        T::Text => "text",
        T::NText => "ntext",
        T::Image => "image",
        T::Xml => "xml",
        T::Udt => "udt",
        T::SSVariant => "sql_variant",
    }
}

/// Nullable integer and float columns only reveal their width through a value.
pub(super) fn refine_type_names(columns: &mut [ColumnMeta], first: &Row) {
    for (meta, (column, data)) in columns.iter_mut().zip(first.cells()) {
        if !matches!(column.column_type(), ColumnType::Intn | ColumnType::Floatn) {
            continue;
        }
        let name = match data {
            ColumnData::U8(_) => "tinyint",
            ColumnData::I16(_) => "smallint",
            ColumnData::I32(_) => "int",
            ColumnData::I64(_) => "bigint",
            ColumnData::F32(_) => "real",
            ColumnData::F64(_) => "float",
            _ => continue,
        };
        meta.type_name = name.to_string();
    }
}

fn text(value: impl Into<Arc<str>>) -> CellValue {
    CellValue::Text(value.into())
}

pub(super) fn cell(data: &ColumnData<'static>) -> CellValue {
    let value = match data {
        ColumnData::U8(v) => v.map(|n| CellValue::Int(n.into())),
        ColumnData::I16(v) => v.map(|n| CellValue::Int(n.into())),
        ColumnData::I32(v) => v.map(|n| CellValue::Int(n.into())),
        ColumnData::I64(v) => v.map(CellValue::Int),
        ColumnData::F32(v) => v.map(|n| {
            // Widening through text keeps 0.1 from showing as 0.10000000149011612.
            CellValue::Float(n.to_string().parse().unwrap_or_else(|_| f64::from(n)))
        }),
        ColumnData::F64(v) => v.map(CellValue::Float),
        ColumnData::Bit(v) => v.map(CellValue::Bool),
        ColumnData::String(v) => v.as_deref().map(text),
        ColumnData::Guid(v) => v.map(|id| CellValue::Uuid(id.to_string().into())),
        ColumnData::Binary(v) => v.as_deref().map(|b| CellValue::Bytes(b.into())),
        ColumnData::Numeric(v) => {
            v.map(|n| CellValue::Decimal(format_decimal(n.value(), n.scale()).into()))
        }
        ColumnData::Xml(v) => v.as_deref().map(|xml| text(xml.to_string())),
        ColumnData::DateTime(_) => {
            return timestamp(NaiveDateTime::from_sql(data), |v| {
                format_date_time(round_to_millis(v))
            });
        }
        ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
            return timestamp(NaiveDateTime::from_sql(data), format_date_time);
        }
        ColumnData::Date(_) => {
            return timestamp(NaiveDate::from_sql(data), |v| v.to_string());
        }
        ColumnData::Time(_) => return timestamp(NaiveTime::from_sql(data), format_time),
        ColumnData::DateTimeOffset(_) => {
            return timestamp(DateTime::<FixedOffset>::from_sql(data), |v| {
                let local = v.naive_local();
                format!(
                    "{} {} {}",
                    local.date(),
                    format_time(local.time()),
                    v.offset()
                )
            });
        }
    };
    value.unwrap_or(CellValue::Null)
}

fn timestamp<T>(value: tiberius::Result<Option<T>>, format: impl FnOnce(T) -> String) -> CellValue {
    match value {
        Ok(Some(v)) => CellValue::Timestamp(format(v).into()),
        Ok(None) => CellValue::Null,
        Err(err) => text(format!("<unreadable date: {err}>")),
    }
}

fn format_date_time(value: NaiveDateTime) -> String {
    format!("{} {}", value.date(), format_time(value.time()))
}

/// `datetime` counts in 1/300 s; SQL Server shows and accepts it rounded to milliseconds.
fn round_to_millis(value: NaiveDateTime) -> NaiveDateTime {
    let rounded = value + TimeDelta::microseconds(500);
    rounded
        .with_nanosecond(rounded.nanosecond() / 1_000_000 * 1_000_000)
        .unwrap_or(value)
}

/// `HH:MM:SS[.fffffff]` with at most the 7 digits SQL Server accepts back in a literal.
fn format_time(time: NaiveTime) -> String {
    let mut out = time.format("%H:%M:%S").to_string();
    let ticks = time.nanosecond() % 1_000_000_000 / 100;
    if ticks > 0 {
        let fraction = format!(".{ticks:07}");
        out.push_str(fraction.trim_end_matches('0'));
    }
    out
}

fn format_decimal(value: i128, scale: u8) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let digits = value.unsigned_abs().to_string();
    let scale = usize::from(scale);
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (integer, fraction) = padded.split_at(padded.len() - scale);
    format!("{sign}{integer}.{fraction}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_decimals_including_negative_fractions() {
        assert_eq!(format_decimal(12345, 2), "123.45");
        assert_eq!(format_decimal(-5, 1), "-0.5");
        assert_eq!(format_decimal(7, 3), "0.007");
        assert_eq!(format_decimal(-42, 0), "-42");
    }

    #[test]
    fn formats_times_with_up_to_seven_fraction_digits() {
        let time = |nanos| NaiveTime::from_hms_nano_opt(1, 2, 3, nanos).unwrap();
        assert_eq!(format_time(time(0)), "01:02:03");
        assert_eq!(format_time(time(997_000_000)), "01:02:03.997");
        assert_eq!(format_time(time(123_456_700)), "01:02:03.1234567");
    }
}
