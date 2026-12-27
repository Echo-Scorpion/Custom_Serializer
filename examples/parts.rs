use custom_serializer::{General, Record};

#[derive(Debug, PartialEq, Record)]
#[record(id = 17, version = 1)]
struct Part<'a> {
    #[field(id = 1, max_len = 24)]
    code: &'a str,
    #[field(id = 2)]
    quantity: i32,
}

fn main() -> custom_serializer::Result<()> {
    let parts = [Part {
        code: "0003-Ø",
        quantity: 12,
    }];
    let bytes = General::encode(&parts)?;
    let decoded = General::decode::<Part>(&bytes)?;
    assert_eq!(parts.as_slice(), decoded);
    Ok(())
}
