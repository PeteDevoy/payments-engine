//! Streams transactions out of CSV one row at a time, so memory use does not grow with the
//! size of the input.

use std::io::Read;

use csv::{ByteRecord, ReaderBuilder, StringRecord, Trim};
use serde::Deserialize;
use thiserror::Error;

use crate::money::{Amount, AmountError};
use crate::transaction::{ClientId, Transaction, TransactionId, TransactionKind};

/// Columns every input must have, in any order.
const REQUIRED_COLUMNS: [&str; 4] = ["type", "client", "tx", "amount"];

/// Byte order marks of UTF-16, little- and big-endian.
const UTF16_BYTE_ORDER_MARKS: [&[u8]; 2] = [b"\xFF\xFE", b"\xFE\xFF"];

/// Yields each row as a [`Row`] or an [`InputError`]. Stops at the end of the input or after
/// an error that is not [`InputError::InvalidRow`].
pub struct TransactionReader<R> {
    csv: csv::Reader<R>,
    headers: StringRecord,
    record: StringRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Counting the header as row 1. Not always the line number: blank lines are not rows.
    pub number: u64,
    pub transaction: Transaction,
}

/// A problem with the input. Only [`InputError::InvalidRow`] lets reading carry on.
#[derive(Debug, Error)]
pub enum InputError {
    #[error("row {row}: {reason}")]
    InvalidRow { row: u64, reason: RowError },
    #[error("input is UTF-16; convert it to UTF-8")]
    Utf16,
    #[error("header has no `{0}` column")]
    MissingColumn(&'static str),
    #[error("header has more than one `{0}` column")]
    DuplicateColumn(&'static str),
    #[error("failed to read input: {0}")]
    Read(csv::Error),
}

/// Why a single row was skipped.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RowError {
    #[error("{0}")]
    Malformed(String),
    #[error("row has {found} fields but the header has {expected}")]
    TooManyFields { found: usize, expected: usize },
    #[error("missing amount")]
    MissingAmount,
    #[error(transparent)]
    InvalidAmount(#[from] AmountError),
}

/// A row as written, before validation.
#[derive(Debug, Deserialize)]
struct CsvRow<'a> {
    #[serde(rename = "type")]
    kind: CsvKind,
    client: u16,
    tx: u32,
    #[serde(default)]
    amount: Option<&'a str>,
}

/// Transaction types as spelled in the input: lowercase only.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum CsvKind {
    Deposit,
    Withdrawal,
    Dispute,
    Resolve,
    Chargeback,
}

impl<R: Read> TransactionReader<R> {
    /// Reads and checks the header row. An empty input is a valid batch with no transactions.
    pub fn new(input: R) -> Result<Self, InputError> {
        let mut csv = ReaderBuilder::new()
            .trim(Trim::All)
            .flexible(true)
            .from_reader(input);
        let headers = read_headers(&mut csv)?;
        Ok(Self {
            csv,
            headers,
            record: StringRecord::new(),
        })
    }

    fn parse_record(&self) -> Result<Row, InputError> {
        let number = find_row_number(self.record.position());
        let transaction = parse_transaction(&self.record, &self.headers).map_err(|reason| {
            InputError::InvalidRow {
                row: number,
                reason,
            }
        })?;
        Ok(Row {
            number,
            transaction,
        })
    }
}

impl<R: Read> Iterator for TransactionReader<R> {
    type Item = Result<Row, InputError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.csv.read_record(&mut self.record) {
            Ok(true) => Some(self.parse_record()),
            Ok(false) => None,
            // Never skip a failed read: carrying on would report balances from partial input.
            Err(error) if error.is_io_error() => Some(Err(InputError::Read(error))),
            Err(error) => Some(Err(InputError::InvalidRow {
                row: find_row_number(error.position()),
                reason: RowError::Malformed(describe(&error, &self.headers)),
            })),
        }
    }
}

impl TryFrom<CsvRow<'_>> for Transaction {
    type Error = RowError;

    fn try_from(row: CsvRow<'_>) -> Result<Self, Self::Error> {
        let kind = match row.kind {
            CsvKind::Deposit => TransactionKind::Deposit(parse_amount(row.amount)?),
            CsvKind::Withdrawal => TransactionKind::Withdrawal(parse_amount(row.amount)?),
            // Any amount on these rows is ignored: it always comes from the disputed deposit.
            CsvKind::Dispute => TransactionKind::Dispute,
            CsvKind::Resolve => TransactionKind::Resolve,
            CsvKind::Chargeback => TransactionKind::Chargeback,
        };
        Ok(Self {
            client: ClientId(row.client),
            transaction_id: TransactionId(row.tx),
            kind,
        })
    }
}

/// A row may have fewer fields than the header, as a dispute without an amount does, but not
/// more: an extra field may be the rest of an amount split by an unquoted comma, and
/// `deposit,1,1,1,000.00` would otherwise deposit 1.
fn parse_transaction(
    record: &StringRecord,
    headers: &StringRecord,
) -> Result<Transaction, RowError> {
    let (found, expected) = (record.len(), headers.len());
    if found > expected {
        return Err(RowError::TooManyFields { found, expected });
    }
    record
        .deserialize::<CsvRow>(Some(headers))
        .map_err(|error| RowError::Malformed(describe(&error, headers)))
        .and_then(Transaction::try_from)
}

fn read_headers<R: Read>(csv: &mut csv::Reader<R>) -> Result<StringRecord, InputError> {
    let raw_headers = csv.byte_headers().map_err(InputError::Read)?;
    if raw_headers.is_empty() {
        return Ok(StringRecord::new());
    }
    if is_utf16(raw_headers) {
        return Err(InputError::Utf16);
    }
    let headers = csv.headers().map_err(InputError::Read)?;
    for column in REQUIRED_COLUMNS {
        match headers.iter().filter(|header| *header == column).count() {
            0 => return Err(InputError::MissingColumn(column)),
            1 => {}
            _ => return Err(InputError::DuplicateColumn(column)),
        }
    }
    Ok(headers.clone())
}

/// Counts rows rather than lines: `csv`'s line numbers fall behind after `\r\n`, `\r` or a blank
/// line, but its record count does not.
fn find_row_number(position: Option<&csv::Position>) -> u64 {
    position.map_or(0, |position| position.record().saturating_add(1))
}

fn is_utf16(raw_headers: &ByteRecord) -> bool {
    let first_header = raw_headers.get(0).unwrap_or_default();
    UTF16_BYTE_ORDER_MARKS
        .iter()
        .any(|mark| first_header.starts_with(mark))
}

fn parse_amount(text: Option<&str>) -> Result<Amount, RowError> {
    let text = text
        .filter(|text| !text.is_empty())
        .ok_or(RowError::MissingAmount)?;
    Ok(text.parse()?)
}

/// The cause of a CSV error, naming the column rather than repeating the position.
fn describe(error: &csv::Error, headers: &StringRecord) -> String {
    match error.kind() {
        csv::ErrorKind::Deserialize { err, .. } => match err.field() {
            Some(index) => {
                let index = usize::try_from(index).unwrap_or(usize::MAX);
                format!("{}: {}", find_column_name(headers, index), err.kind())
            }
            None => err.kind().to_string(),
        },
        csv::ErrorKind::Utf8 { err, .. } => {
            format!(
                "{}: not valid UTF-8",
                find_column_name(headers, err.field())
            )
        }
        _ => error.to_string(),
    }
}

fn find_column_name(headers: &StringRecord, index: usize) -> String {
    headers
        .get(index)
        .map_or_else(|| format!("column {index}"), str::to_owned)
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    /// Every row of `input`, as transactions or skip reasons.
    fn read_all(input: &str) -> Vec<Result<Row, String>> {
        TransactionReader::new(input.as_bytes())
            .unwrap()
            .map(|row| row.map_err(|error| error.to_string()))
            .collect()
    }

    fn row(number: u64, client: u16, transaction_id: u32, kind: TransactionKind) -> Row {
        let transaction = Transaction {
            client: ClientId(client),
            transaction_id: TransactionId(transaction_id),
            kind,
        };
        Row {
            number,
            transaction,
        }
    }

    fn amount(text: &str) -> Amount {
        text.parse().unwrap()
    }

    fn header_error(input: &[u8]) -> InputError {
        TransactionReader::new(input)
            .err()
            .expect("header should be refused")
    }

    #[test]
    fn reads_every_transaction_type() {
        let rows = read_all(
            "type,client,tx,amount\n\
             deposit,1,1,1.5\n\
             withdrawal,2,2,0.25\n\
             dispute,1,1,\n\
             resolve,1,1,\n\
             chargeback,1,1,\n",
        );
        assert_eq!(
            rows,
            [
                Ok(row(2, 1, 1, TransactionKind::Deposit(amount("1.5")))),
                Ok(row(3, 2, 2, TransactionKind::Withdrawal(amount("0.25")))),
                Ok(row(4, 1, 1, TransactionKind::Dispute)),
                Ok(row(5, 1, 1, TransactionKind::Resolve)),
                Ok(row(6, 1, 1, TransactionKind::Chargeback)),
            ]
        );
    }

    #[test]
    fn accepts_whitespace_around_fields_and_headers() {
        let rows = read_all(" type , client ,\ttx\t, amount \n deposit , 1 ,\t2\t, 3.0 \n");
        assert_eq!(
            rows,
            [Ok(row(2, 1, 2, TransactionKind::Deposit(amount("3"))))]
        );
    }

    #[test]
    fn accepts_dispute_steps_with_or_without_the_amount_column() {
        let rows =
            read_all("type,client,tx,amount\ndispute,1,1\nresolve,1,1,\nchargeback,1,1,5.0\n");
        assert_eq!(
            rows,
            [
                Ok(row(2, 1, 1, TransactionKind::Dispute)),
                Ok(row(3, 1, 1, TransactionKind::Resolve)),
                Ok(row(4, 1, 1, TransactionKind::Chargeback)),
            ]
        );
    }

    #[test]
    fn skips_a_row_with_more_fields_than_the_header() {
        // Without quotes, `1,000.00` is two fields; reading the first alone would deposit 1.
        let rows = read_all("type,client,tx,amount\ndeposit,1,1,1,000.00\ndeposit,1,2,1\n");
        assert_eq!(
            rows,
            [
                Err("row 2: row has 5 fields but the header has 4".to_owned()),
                Ok(row(3, 1, 2, TransactionKind::Deposit(amount("1")))),
            ]
        );
    }

    #[test]
    fn accepts_columns_in_any_order() {
        let rows = read_all("amount,tx,type,client\n2.0,7,deposit,3\n");
        assert_eq!(
            rows,
            [Ok(row(2, 3, 7, TransactionKind::Deposit(amount("2"))))]
        );
    }

    #[test]
    fn accepts_every_line_ending() {
        for input in [
            "type,client,tx,amount\ndeposit,1,1,1\ndeposit,1,2,1\n",
            "type,client,tx,amount\r\ndeposit,1,1,1\r\ndeposit,1,2,1\r\n",
            "type,client,tx,amount\rdeposit,1,1,1\rdeposit,1,2,1\r",
            "type,client,tx,amount\ndeposit,1,1,1\ndeposit,1,2,1",
        ] {
            let rows = read_all(input);
            assert_eq!(rows.len(), 2, "{input:?}");
            assert!(rows.iter().all(Result::is_ok), "{input:?}");
        }
    }

    #[test]
    fn skips_a_utf8_byte_order_mark() {
        let rows = read_all("\u{FEFF}type,client,tx,amount\ndeposit,1,1,1\n");
        assert_eq!(
            rows,
            [Ok(row(2, 1, 1, TransactionKind::Deposit(amount("1"))))]
        );
    }

    #[test]
    fn empty_input_has_no_rows() {
        assert_eq!(read_all(""), []);
        assert_eq!(read_all("type,client,tx,amount\n"), []);
    }

    #[test]
    fn reports_each_invalid_row_with_its_number_and_carries_on() {
        let input = "type,client,tx,amount\n\
                     Deposit,1,1,1\n\
                     transfer,1,2,1\n\
                     deposit,65536,3,1\n\
                     deposit,-1,4,1\n\
                     deposit,1,4294967296,1\n\
                     deposit,1,5,\n\
                     withdrawal,1,6\n\
                     deposit,1,7,-1\n\
                     deposit,1,8,1.00001\n\
                     deposit,1,9,1e3\n\
                     deposit,1,10,1\n";
        let mut skipped_rows = Vec::new();
        let mut transactions = Vec::new();
        for row in TransactionReader::new(input.as_bytes()).unwrap() {
            match row {
                Ok(row) => transactions.push(row),
                Err(InputError::InvalidRow { row, .. }) => skipped_rows.push(row),
                Err(error) => panic!("reading stopped: {error}"),
            }
        }
        assert_eq!(skipped_rows, (2..=11).collect::<Vec<_>>());
        let deposit = row(12, 1, 10, TransactionKind::Deposit(amount("1")));
        assert_eq!(transactions, [deposit]);
    }

    #[test]
    fn explains_why_a_row_was_skipped() {
        let reasons = read_all(
            "type,client,tx,amount\n\
             deposit,1,1,\n\
             deposit,1,2,0\n\
             withdraw,1,3,1\n\
             deposit,65536,4,1\n",
        );
        let expected = [
            "row 2: missing amount",
            "row 3: amount `0` is not greater than zero",
            "row 4: unknown variant `withdraw`, expected one of \
             `deposit`, `withdrawal`, `dispute`, `resolve`, `chargeback`",
            "row 5: client: number too large to fit in target type",
        ];
        assert_eq!(reasons, expected.map(|reason| Err(reason.to_owned())));
    }

    #[test]
    fn numbers_rows_the_same_whatever_the_line_endings() {
        let lines: [&[u8]; 10] = [
            b"type,client,tx,amount",
            b"deposit,1,1,1",
            b"",
            b"deposit,1,2,",
            b"",
            b"",
            b"deposit,1,3,\"1",
            b"2\"",
            b"d\xE9posit,1,4,1",
            b"deposit,1,5,1",
        ];
        // Blank lines are not rows, and the quoted field on lines 7 and 8 makes one row.
        let row_numbers = [2, 3, 4, 5, 6];
        for line_ending in ["\n", "\r\n", "\r"] {
            let mut input = lines.join(line_ending.as_bytes());
            input.extend_from_slice(line_ending.as_bytes());
            let reported_rows: Vec<u64> = TransactionReader::new(&input[..])
                .unwrap()
                .map(|row| match row {
                    Ok(row) => row.number,
                    Err(InputError::InvalidRow { row, .. }) => row,
                    Err(error) => panic!("reading stopped: {error}"),
                })
                .collect();
            assert_eq!(reported_rows, row_numbers, "{line_ending:?}");
        }
    }

    #[test]
    fn skips_a_row_that_is_not_utf8() {
        let input = b"type,client,tx,amount\nd\xE9p\xF4t,1,1,1\ndeposit,1,2,1\n";
        let rows: Vec<_> = TransactionReader::new(&input[..]).unwrap().collect();
        let reason = rows[0].as_ref().map_err(ToString::to_string).err();
        assert_eq!(reason.as_deref(), Some("row 2: type: not valid UTF-8"));
        assert!(rows[1].is_ok());
    }

    #[test]
    fn refuses_utf16_input() {
        for mark in UTF16_BYTE_ORDER_MARKS {
            let input = [mark, b"t\0y\0p\0e\0"].concat();
            assert!(matches!(header_error(&input), InputError::Utf16));
        }
    }

    #[test]
    fn refuses_a_header_without_every_required_column() {
        let error = header_error(b"type,client,amount\ndeposit,1,1.0\n");
        assert!(matches!(error, InputError::MissingColumn("tx")));
        let error = header_error(b"deposit,1,1,1.0\n");
        assert!(matches!(error, InputError::MissingColumn("type")));
    }

    #[test]
    fn refuses_a_header_that_repeats_a_required_column() {
        let error = header_error(b"type,client,tx,amount,amount\ndeposit,1,1,1.0,2.0\n");
        assert!(matches!(error, InputError::DuplicateColumn("amount")));
    }

    #[test]
    fn stops_with_a_read_error_when_the_input_fails() {
        /// Yields `data`, then fails.
        struct FailingReader<'a> {
            data: &'a [u8],
        }
        impl Read for FailingReader<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if self.data.is_empty() {
                    return Err(io::Error::other("disk on fire"));
                }
                let count = self.data.read(buffer)?;
                Ok(count)
            }
        }
        let input = FailingReader {
            data: b"type,client,tx,amount\ndeposit,1,1,1\n",
        };
        let rows: Vec<_> = TransactionReader::new(input).unwrap().collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_ok());
        assert!(matches!(&rows[1], Err(InputError::Read(error)) if error.is_io_error()));
    }
}
