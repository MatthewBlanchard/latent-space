//! Stream hot typed fields directly into the record buffer. Flattened pilot
//! views don't advertise their field count, so patch it after the last entry.
use super::{key, number, object, string};
use serde::de::value::Error;
use serde::{Serialize, ser::*};
type Result<T = ()> = std::result::Result<T, Error>;

pub(super) struct Writer<'a>(pub &'a mut Vec<u8>);
pub(super) struct Collection<'a> {
    out: &'a mut Vec<u8>,
    count_at: Option<usize>,
    count: usize,
}
impl<'a> Writer<'a> {
    fn collection(self, tag: u8, len: Option<usize>) -> Collection<'a> {
        self.0.push(tag);
        let count_at = len.is_none().then_some(self.0.len());
        number(self.0, len.unwrap_or(0) as u64);
        Collection {
            out: self.0,
            count_at,
            count: 0,
        }
    }
    fn variant(&mut self, name: &str) {
        object(self.0, 1);
        key(self.0, name);
    }
}
impl Collection<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, v: &T) -> Result {
        self.count += 1;
        v.serialize(Writer(self.out))
    }
    fn finish(self) -> Result {
        if let Some(at) = self.count_at {
            if self.count < 128 {
                self.out[at] = self.count as u8;
            } else {
                let mut bytes = Vec::new();
                number(&mut bytes, self.count as u64);
                self.out.splice(at..=at, bytes);
            }
        }
        Ok(())
    }
}
macro_rules! integer {
    ($method:ident,$ty:ty,$via:ident) => {
        fn $method(self, v: $ty) -> Result {
            self.$via(v.into())
        }
    };
}
impl<'a> Serializer for Writer<'a> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Collection<'a>;
    type SerializeTuple = Collection<'a>;
    type SerializeTupleStruct = Collection<'a>;
    type SerializeTupleVariant = Collection<'a>;
    type SerializeMap = Collection<'a>;
    type SerializeStruct = Collection<'a>;
    type SerializeStructVariant = Collection<'a>;
    fn serialize_bool(self, v: bool) -> Result {
        self.0.push(1 + u8::from(v));
        Ok(())
    }
    integer!(serialize_i8, i8, serialize_i64);
    integer!(serialize_i16, i16, serialize_i64);
    integer!(serialize_i32, i32, serialize_i64);
    integer!(serialize_u8, u8, serialize_u64);
    integer!(serialize_u16, u16, serialize_u64);
    integer!(serialize_u32, u32, serialize_u64);
    fn serialize_i64(self, v: i64) -> Result {
        if v >= 0 {
            return self.serialize_u64(v as u64);
        }
        self.0.push(4);
        number(self.0, v.unsigned_abs());
        Ok(())
    }
    fn serialize_u64(self, v: u64) -> Result {
        if v < 247 {
            self.0.push(v as u8 + 9);
        } else {
            self.0.push(3);
            number(self.0, v);
        }
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> Result {
        self.serialize_f64(v.into())
    }
    fn serialize_f64(self, v: f64) -> Result {
        if !v.is_finite() {
            return Err(serde::ser::Error::custom("nonfinite number"));
        }
        self.0.push(5);
        self.0.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }
    fn serialize_char(self, v: char) -> Result {
        self.serialize_str(v.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(self, v: &str) -> Result {
        self.0.push(6);
        string(self.0, v);
        Ok(())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result {
        v.serialize(self)
    }
    fn serialize_none(self) -> Result {
        self.serialize_unit()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result {
        v.serialize(self)
    }
    fn serialize_unit(self) -> Result {
        self.0.push(0);
        Ok(())
    }
    fn serialize_unit_struct(self, _: &str) -> Result {
        self.serialize_unit()
    }
    fn serialize_unit_variant(self, _: &str, _: u32, name: &str) -> Result {
        self.serialize_str(name)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &str, v: &T) -> Result {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        mut self,
        _: &str,
        _: u32,
        name: &str,
        v: &T,
    ) -> Result {
        self.variant(name);
        v.serialize(self)
    }
    fn serialize_seq(self, n: Option<usize>) -> Result<Collection<'a>> {
        Ok(self.collection(8, n))
    }
    fn serialize_tuple(self, n: usize) -> Result<Collection<'a>> {
        self.serialize_seq(Some(n))
    }
    fn serialize_tuple_struct(self, _: &str, n: usize) -> Result<Collection<'a>> {
        self.serialize_tuple(n)
    }
    fn serialize_tuple_variant(
        mut self,
        _: &str,
        _: u32,
        name: &str,
        n: usize,
    ) -> Result<Collection<'a>> {
        self.variant(name);
        self.serialize_tuple(n)
    }
    fn serialize_map(self, n: Option<usize>) -> Result<Collection<'a>> {
        Ok(self.collection(7, n))
    }
    fn serialize_struct(self, _: &str, n: usize) -> Result<Collection<'a>> {
        self.serialize_map(Some(n))
    }
    fn serialize_struct_variant(
        mut self,
        _: &str,
        _: u32,
        name: &str,
        n: usize,
    ) -> Result<Collection<'a>> {
        self.variant(name);
        self.serialize_map(Some(n))
    }
}

macro_rules! sequence {
    ($kind:ident,$method:ident) => {
        impl $kind for Collection<'_> {
            type Ok = ();
            type Error = Error;
            fn $method<T: Serialize + ?Sized>(&mut self, v: &T) -> Result {
                self.item(v)
            }
            fn end(self) -> Result {
                self.finish()
            }
        }
    };
}
sequence!(SerializeSeq, serialize_element);
sequence!(SerializeTuple, serialize_element);
sequence!(SerializeTupleStruct, serialize_field);
sequence!(SerializeTupleVariant, serialize_field);
macro_rules! structure {
    ($kind:ident) => {
        impl $kind for Collection<'_> {
            type Ok = ();
            type Error = Error;
            fn serialize_field<T: Serialize + ?Sized>(&mut self, k: &str, v: &T) -> Result {
                key(self.out, k);
                self.item(v)
            }
            fn end(self) -> Result {
                self.finish()
            }
        }
    };
}
structure!(SerializeStruct);
structure!(SerializeStructVariant);
impl SerializeMap for Collection<'_> {
    type Ok = ();
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result {
        // Flattened fields and inventory maps have string keys. Numeric
        // identifiers in nested tables use their decimal map spelling.
        match serde_json::to_value(k).map_err(serde::ser::Error::custom)? {
            serde_json::Value::String(s) => key(self.out, &s),
            serde_json::Value::Number(n) => key(self.out, &n.to_string()),
            _ => return Err(serde::ser::Error::custom("unsupported map key")),
        }
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result {
        self.item(v)
    }
    fn end(self) -> Result {
        self.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Place, wire};
    #[derive(Serialize)]
    struct View {
        #[serde(flatten)]
        fields: std::collections::BTreeMap<String, u64>,
        actions: Vec<Action>,
        nested: (i64, Option<String>, bool, f64),
    }

    #[test]
    fn typed_projection_matches_the_snapshot() {
        let v = View {
            fields: (0..180)
                .map(|i| (format!("item/{i}"), u64::MAX - i))
                .collect(),
            actions: vec![
                Action::Fly(Place::Orbit(3)),
                Action::Dock,
                Action::Buy {
                    item: "ore".into(),
                    max_lot_credits: u64::MAX,
                },
            ],
            nested: (i64::MIN, None, true, 0.125),
        };
        let mut record = wire::Record::new();
        record.typed("state", &v).unwrap();
        assert_eq!(
            wire::decode(&record.finish()).unwrap()["state"],
            serde_json::json!(v)
        );
    }
}
