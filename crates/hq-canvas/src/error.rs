/// Why a canvas could not be read or drawn. The words are for the model that wrote the markup:
/// they say where, what is wrong and what would be right.
#[derive(Debug, thiserror::Error)]
pub enum CanvasError {
    #[error("line {line}: {message}")]
    Markup { line: u32, message: String },
    #[error("{0}")]
    Limit(String),
    #[error("{0}")]
    NotFound(String),
    #[error("could not draw: {0}")]
    Render(String),
}
