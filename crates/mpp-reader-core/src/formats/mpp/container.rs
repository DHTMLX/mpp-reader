use std::io::{Cursor, Read};

pub(crate) trait Container {
    fn stream(&mut self, path: &str) -> Result<Option<Vec<u8>>, String>;
}

const MAX_STREAM_SIZE: usize = 128 * 1024 * 1024;

pub(crate) struct CfbContainer<'a> {
    inner: cfb::CompoundFile<Cursor<&'a [u8]>>,
}

impl<'a> CfbContainer<'a> {
    pub(crate) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        cfb::CompoundFile::open(Cursor::new(bytes))
            .map(|inner| Self { inner })
            .map_err(|error| error.to_string())
    }
}

impl Container for CfbContainer<'_> {
    fn stream(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let path = format!("/{path}");
        if !self.inner.exists(&path) {
            return Ok(None);
        }
        let mut stream = self
            .inner
            .open_stream(&path)
            .map_err(|error| error.to_string())?;
        let capacity = usize::try_from(stream.len())
            .map_err(|_| "container stream size does not fit this platform".to_owned())?;
        if capacity > MAX_STREAM_SIZE {
            return Err(format!(
                "container stream exceeds the {} MiB safety limit",
                MAX_STREAM_SIZE / (1024 * 1024)
            ));
        }
        let mut bytes = Vec::with_capacity(capacity);
        stream
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(Some(bytes))
    }
}
