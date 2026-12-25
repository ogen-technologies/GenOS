//! Portable byte streams. Host paths remain behind the `std` feature.
#[cfg(feature = "std")]
pub use std::io::{Cursor, Error, Read, Write};

#[cfg(not(feature = "std"))]
mod portable {
    use alloc::vec::Vec;
    #[derive(Debug, Clone, Copy, Eq, PartialEq)]
    pub enum Error {
        UnexpectedEof,
        Capacity,
        Device,
    }
    impl core::fmt::Display for Error {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str(match self {
                Self::UnexpectedEof => "unexpected EOF",
                Self::Capacity => "stream capacity",
                Self::Device => "stream device",
            })
        }
    }
    impl core::error::Error for Error {}
    pub trait Read {
        fn read(&mut self, output: &mut [u8]) -> Result<usize, Error>;
        fn read_exact(&mut self, mut output: &mut [u8]) -> Result<(), Error> {
            while !output.is_empty() {
                let n = self.read(output)?;
                if n == 0 || n > output.len() {
                    return Err(Error::UnexpectedEof);
                }
                output = &mut output[n..];
            }
            Ok(())
        }
        fn chain<R: Read>(self, next: R) -> Chain<Self, R>
        where
            Self: Sized,
        {
            Chain {
                first: self,
                next,
                exhausted: false,
            }
        }
    }
    impl<R: Read + ?Sized> Read for &mut R {
        fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
            (**self).read(output)
        }
    }
    pub struct Chain<L, R> {
        first: L,
        next: R,
        exhausted: bool,
    }
    impl<L: Read, R: Read> Read for Chain<L, R> {
        fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
            if output.is_empty() {
                return Ok(0);
            }
            if !self.exhausted {
                let n = self.first.read(output)?;
                if n > 0 {
                    return Ok(n);
                }
                self.exhausted = true;
            }
            self.next.read(output)
        }
    }
    pub struct Cursor<T> {
        inner: T,
        position: usize,
    }
    impl<T> Cursor<T> {
        pub const fn new(inner: T) -> Self {
            Self { inner, position: 0 }
        }
    }
    impl<T: AsRef<[u8]>> Read for Cursor<T> {
        fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
            let source = &self.inner.as_ref()[self.position..];
            let count = source.len().min(output.len());
            output[..count].copy_from_slice(&source[..count]);
            self.position += count;
            Ok(count)
        }
    }
    pub trait Write {
        fn write_all(&mut self, input: &[u8]) -> Result<(), Error>;
        fn flush(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }
    impl Write for Vec<u8> {
        fn write_all(&mut self, input: &[u8]) -> Result<(), Error> {
            self.try_reserve(input.len()).map_err(|_| Error::Capacity)?;
            self.extend_from_slice(input);
            Ok(())
        }
    }
}
#[cfg(not(feature = "std"))]
pub use portable::*;
