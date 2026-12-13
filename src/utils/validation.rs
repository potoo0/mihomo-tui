use std::fmt;
use std::num::NonZeroU16;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A trimmed, non-empty view of a string.
pub struct NonEmptyStr<'a>(&'a str);

impl<'a> NonEmptyStr<'a> {
    pub fn as_str(&self) -> &'a str {
        self.0
    }
}

impl<'a> TryFrom<&'a str> for NonEmptyStr<'a> {
    type Error = EmptyString;

    fn try_from(value: &'a str) -> Result<Self, Self::Error> {
        let value = value.trim();
        if value.is_empty() { Err(EmptyString) } else { Ok(Self(value)) }
    }
}

#[derive(Debug)]
pub struct EmptyString;

impl fmt::Display for EmptyString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Expected non-empty text")
    }
}

impl std::error::Error for EmptyString {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Port(NonZeroU16);

impl Port {
    pub fn get(&self) -> u16 {
        self.0.get()
    }
}

impl FromStr for Port {
    type Err = InvalidPort;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.trim().parse::<NonZeroU16>().map(Self).map_err(|_| InvalidPort)
    }
}

#[derive(Debug)]
pub struct InvalidPort;

impl fmt::Display for InvalidPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Expected an integer from 1 to 65535")
    }
}

impl std::error::Error for InvalidPort {}
