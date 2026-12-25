//! Helpers to save and restore the state of components.

/// Saves and restores arrays of any length, which the serialization library only does up to 32 items.
pub(crate) mod array {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(
        array: &[T; N],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        array.as_slice().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(
        deserializer: D,
    ) -> Result<[T; N], D::Error> {
        Vec::deserialize(deserializer)?
            .try_into()
            .map_err(|_| D::Error::custom("an array has the wrong length"))
    }
}
