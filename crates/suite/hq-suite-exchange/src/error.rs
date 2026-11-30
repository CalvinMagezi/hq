use hq_convert::ingest::FormulaReadError;

/// Why a file could not be used as an exchange workbook. Fixed wording, no content of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error("Only .xlsx files can be read. Save the file as .xlsx and try again.")]
    NotXlsx,
    #[error("The file contains macros, which HQ does not open.")]
    Macros,
    #[error("The file links to other workbooks, which HQ does not follow.")]
    ExternalLinks,
    #[error("The file contains embedded objects, which HQ does not open.")]
    EmbeddedObjects,
    #[error("The file is too large to read safely.")]
    TooLarge,
    #[error("The file has too many rows.")]
    TooManyRows,
    #[error("The file has too many columns.")]
    TooManyColumns,
    #[error("The file could not be read.")]
    Malformed,
    #[error("This is not a workbook HQ published.")]
    NotOurs,
    #[error("This workbook was published for a different file.")]
    WrongFile,
    #[error("This workbook is from an earlier publish. Publish again and copy the changes over.")]
    OlderPublish,
    #[error("The columns of this workbook are not the ones HQ published.")]
    LayoutChanged,
}

impl From<FormulaReadError> for ReadError {
    fn from(e: FormulaReadError) -> Self {
        match e {
            FormulaReadError::NotXlsx => Self::NotXlsx,
            FormulaReadError::Macros => Self::Macros,
            FormulaReadError::ExternalLinks => Self::ExternalLinks,
            FormulaReadError::EmbeddedObjects => Self::EmbeddedObjects,
            FormulaReadError::TooLarge => Self::TooLarge,
            FormulaReadError::TooManyRows => Self::TooManyRows,
            FormulaReadError::TooManyColumns => Self::TooManyColumns,
            FormulaReadError::Malformed => Self::Malformed,
        }
    }
}

/// Why a workbook could not be built. Names the kind of problem, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ExchangeError {
    #[error("the file id must be 32 lowercase hex characters")]
    BadFileId,
    #[error("the publish id must be 32 lowercase hex characters")]
    BadPublishId,
    #[error("the sheet name is not usable")]
    BadSheetName,
    #[error("a column is not usable")]
    BadColumn,
    #[error("a row is not usable")]
    BadRow,
    #[error("there are more rows or columns than an exchange workbook can hold")]
    TooBig,
    #[error("the workbook could not be written")]
    Write,
}
