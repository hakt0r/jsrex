//! Typed parser errors. They carry enough context to be actionable without a
//! second help lookup.

use std::fmt;

#[derive(Debug)]
pub enum ParseError {
    UnknownCommand {
        name: String,
        nearest: Option<String>,
    },
    UnknownFlag {
        command: String,
        flag: String,
        nearest: Option<String>,
    },
    MissingValue {
        flag: String,
    },
    UnexpectedValue {
        flag: String,
    },
    RepeatedFlag {
        flag: String,
    },
    InvalidValue {
        flag: String,
        value: String,
        allowed: &'static [&'static str],
    },
    InvalidNumber {
        flag: String,
        value: String,
    },
    MissingPositional {
        command: String,
        positional: String,
    },
    TooManyPositionals {
        command: String,
        usage: &'static str,
    },
    MissingFlag {
        command: String,
        flag: String,
    },
    Conflict {
        left: String,
        right: String,
    },
    MissingRequired {
        flag: String,
        requires: String,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCommand { name, nearest } => {
                write!(formatter, "unknown command `{name}`")?;
                if let Some(nearest) = nearest {
                    write!(formatter, "\n\ndid you mean `{nearest}`?")?;
                }
                write!(formatter, "\n\nRun `jsrex help`.")
            }
            Self::UnknownFlag {
                command,
                flag,
                nearest,
            } => {
                write!(formatter, "unknown flag `{flag}` for {command}")?;
                if let Some(nearest) = nearest {
                    write!(formatter, "\n\ndid you mean `{nearest}`?")?;
                }
                write!(formatter, "\n\nRun `jsrex {command} --help`.")
            }
            Self::MissingValue { flag } => write!(formatter, "`--{flag}` needs a value"),
            Self::UnexpectedValue { flag } => write!(formatter, "`--{flag}` does not take a value"),
            Self::RepeatedFlag { flag } => write!(formatter, "`--{flag}` may be given once"),
            Self::InvalidValue {
                flag,
                value,
                allowed,
            } => write!(
                formatter,
                "`--{flag}` expects one of: {} (got `{value}`)",
                allowed.join(", ")
            ),
            Self::InvalidNumber { flag, value } => {
                write!(formatter, "`--{flag}` needs a number (got `{value}`)")
            }
            Self::MissingPositional {
                command,
                positional,
            } => write!(formatter, "{command} needs <{positional}>"),
            Self::TooManyPositionals { command, usage } => {
                write!(
                    formatter,
                    "too many arguments for {command}\n\nUSAGE:\n  {usage}"
                )
            }
            Self::MissingFlag { command, flag } => write!(formatter, "{command} needs --{flag}"),
            Self::Conflict { left, right } => {
                write!(
                    formatter,
                    "`--{left}` and `--{right}` cannot be used together"
                )
            }
            Self::MissingRequired { flag, requires } => {
                write!(formatter, "`--{flag}` requires `--{requires}`")
            }
        }
    }
}
