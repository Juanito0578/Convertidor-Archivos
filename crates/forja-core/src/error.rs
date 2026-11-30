use crate::Format;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("conversión no soportada: {from} → {to}")]
    Unsupported { from: Format, to: Format },
    #[error("no se pudo leer la entrada ({format}): {msg}")]
    Decode { format: Format, msg: String },
    #[error("no se pudo escribir la salida ({format}): {msg}")]
    Encode { format: Format, msg: String },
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
}
