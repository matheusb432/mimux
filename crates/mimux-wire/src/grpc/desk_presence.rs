use mimux_models::push_notifications::desk_presence::DeskPresence;

use super::DecodeModelError;
use crate::pb;

impl From<DeskPresence> for pb::DeskPresence {
    fn from(presence: DeskPresence) -> Self {
        match presence {
            DeskPresence::Active => Self::Active,
            DeskPresence::Away => Self::Away,
        }
    }
}

pub fn decode_desk_presence(value: i32) -> Result<DeskPresence, DecodeModelError> {
    match pb::DeskPresence::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("presence"))?
    {
        pb::DeskPresence::Unspecified => Err(DecodeModelError::UnknownEnum("presence")),
        pb::DeskPresence::Active => Ok(DeskPresence::Active),
        pb::DeskPresence::Away => Ok(DeskPresence::Away),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_round_trips_and_an_unspecified_one_is_refused() {
        for presence in [DeskPresence::Active, DeskPresence::Away] {
            let encoded = pb::DeskPresence::from(presence) as i32;
            assert_eq!(decode_desk_presence(encoded), Ok(presence));
        }
        assert!(decode_desk_presence(0).is_err());
        assert!(decode_desk_presence(9).is_err());
    }
}
