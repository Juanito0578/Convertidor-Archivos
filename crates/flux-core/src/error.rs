use crate::Format;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("conversión no disponible: {from} → {to}")]
    Unsupported { from: Format, to: Format },
    #[error("no se pudo leer la entrada ({format}): {msg}")]
    Decode { format: Format, msg: String },
    #[error("no se pudo escribir la salida ({format}): {msg}")]
    Encode { format: Format, msg: String },
    #[error("{engine} falló: {msg}")]
    Tool { engine: &'static str, msg: String },
    #[error("cancelado")]
    Cancelled,
    #[error("error de archivo: {0}")]
    Io(String),
}

impl Error {
    pub(crate) fn decode(format: Format, msg: impl ToString) -> Self {
        Self::Decode {
            format,
            msg: msg.to_string(),
        }
    }
    pub(crate) fn encode(format: Format, msg: impl ToString) -> Self {
        Self::Encode {
            format,
            msg: msg.to_string(),
        }
    }
    pub(crate) fn io(e: impl ToString) -> Self {
        Self::Io(e.to_string())
    }
}
