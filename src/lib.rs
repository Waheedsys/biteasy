//! biteasy — a tiny append-only key/value store.
//!
//! ============================================================
//!  ERRORS I HIT + FIXES + WHAT I LEARNED
//! ============================================================
//!
//! 1) `cannot find type pathbuf in this scope`
//!    Code:   path: pathbuf
//!    Why:    Rust names are CASE-SENSITIVE. `pathbuf` and `PathBuf` are two
//!            different names. The error also pointed at
//!            `library/std/src/path.rs:1215` — that is the standard library's
//!            own file where PathBuf is defined, NOT a file in my project.
//!    Fix:    path: PathBuf        (with `use std::path::PathBuf;`)
//!
//! 2) `associated function in impl without body`
//!    Code:   impl Store { pub fn open(...) -> io::Result<Self>; }
//!    Why:    A normal `impl` block must contain REAL function bodies `{ ... }`.
//!            Only a `trait` may declare a signature ending in `;` with no body.
//!    Fix:    Either write bodies, OR move the signatures into `pub trait Store`.
//!
//! 3) `the name Store is defined multiple times`
//!    Code:   pub struct Store { ... }  AND  pub trait Store { ... }
//!    Why:    structs, traits, enums and type aliases all live in the same
//!            "type namespace" inside a module. One name can only be one item.
//!    Fix:    Rename one: `trait Store` + `struct FileStore`.
//!
//! 4) `the size for values of type Self cannot be known at compilation time`
//!    (required by an implicit `Sized` bound in `Result`)
//!    Code:   fn open(...) -> io::Result<Self>;
//!    Why:    `io::Result<Self>` stores `Self` BY VALUE. To lay it out in memory
//!            the compiler must know its size. A trait can be implemented for an
//!            unsized type (`str`, `[u8]`, `dyn Store`), so `Self` is not
//!            guaranteed to have a known size.
//!    Fix:    fn open(...) -> io::Result<Self> where Self: Sized;
//!            Methods taking `&self` / `&mut self` are fine — a reference has a
//!            known size even when the thing it points to does not.
//!
//! 5) `visibility qualifiers are not permitted here`  (the next one waiting)
//!    Code:   pub trait Store { pub fn put(...); }
//!    Why:    Items inside a trait are always public. `pub` there is illegal.
//!    Fix:    Remove `pub` from trait methods; keep `pub trait Store`.
//!
//! ============================================================
//!  RULES OF THUMB
//! ============================================================
//! * Rust is case-sensitive: PathBuf != pathbuf.
//! * `struct` = data, plus `impl` with real bodies.
//!   `trait` = the interface: signatures only, no fields, no data.
//! * A trait CANNOT have fields. `file`, `index`, `path` belong in `FileStore`.
//! * One name = one item per namespace. If two things share a name, rename one.
//! * Returning or storing `Self` by value  ->  add `where Self: Sized`.
//! * `open` returning `Self` makes the trait NOT usable as `dyn Store`.
//!   If I need `Box<dyn Store>`, move `open` out into `impl FileStore`.
//! * If an error mentions `library/std/...`, that is where the type is DEFINED,
//!   not a bug in my code — always look at the line in MY file just above it.
//! * Read the compiler's `help:` line. It almost always contains the fix.
//! * I don't have to memorise these. The compiler teaches them one error at a
//!   time, and the same handful of rules (sizes, names, traits) repeat forever.
//!   SeekFrom takes one parameter start or end from where to start the cursor in the file
//!   using that we can read and write in the file exact buffer self.file.seek(SeekFrom::Start()) and self.file.seek(SeekFrom::End())
//! 
//! Situation                                                      Use
//! I/O, parsing user input, anything the OS decides               ?
//! Invariant proven by construction (fixed-size slice → array)    .unwrap() / .expect("why it can't fail")
//! Tests, prototypes, main()                                      .unwrap() / .expect()
//! 

use crate::io::SeekFrom;
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::io::prelude::*;
use std::path::PathBuf;
pub const HEADER_SIZE: usize = 25;
use std::time::{SystemTime, UNIX_EPOCH};
pub struct Record {
    key: Vec<u8>,
    value: Vec<u8>,
    timestamp: u64,
    tombstone: u8,
}

pub struct IndexEntry {
    value_start: usize,
    value_len: usize,
    timestamp: u64,
}

pub struct FileStore {
    file: File,
    index: HashMap<Vec<u8>, IndexEntry>,
    path: PathBuf,
}

pub trait Store {
    fn open(path: impl Into<PathBuf>) -> io::Result<Self>
    where
        Self: Sized;
    fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()>;
    fn get(&mut self, key: &[u8]) -> io::Result<Option<Vec<u8>>>;
    fn delete(&mut self, key: &[u8]) -> io::Result<bool>;
    fn keys(&self) -> Vec<Vec<u8>>;
    fn len(&self) -> usize;
}

impl Store for FileStore {
    fn open(path: impl Into<PathBuf>) -> io::Result<Self>
    where
        Self: Sized,
    {
        let path = path.into();
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .open(&path)?;
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        let index = Self::build_index(&content);
        Ok(FileStore { file, index, path })
    }

    fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()> {
        let record = Record {
            key: key.to_vec(),
            value: value.to_vec(),
            timestamp: now_secs(),
            tombstone: 0,
        };
        self.write_record(record)
    }

    fn get(&mut self, key: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let Some(entry) = self.index.get(key) else {
            return Ok(None);
        };
        let mut buf = vec![0u8; entry.value_len];
        self.file.seek(SeekFrom::Start(entry.value_start as u64))?;
        self.file.read_exact(&mut buf)?;
        Ok(Some(buf))
    }

    fn delete(&mut self, key: &[u8]) -> io::Result<bool> {
        if self.index.contains_key(key) {
            let record = Record {
                key: key.to_vec(),
                value: Vec::new(),
                timestamp: now_secs(),
                tombstone: 1,
            };
            self.write_record(record)?;
            self.index.remove(key);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn keys(&self) -> Vec<Vec<u8>>{
        self.index.keys().cloned().collect()
    }
    fn len(&self) -> usize{
        self.index.len()
    }
}

impl FileStore {
    // private write into file function
    fn write_record(&mut self, r: Record) -> std::io::Result<()> {
        let mut buf:Vec<u8> = Vec::with_capacity(HEADER_SIZE + r.key.len() + r.value.len());
        let key_len = r.key.len();
        let value_len = r.value.len();
        let tombstone = &[r.tombstone];
        buf.extend_from_slice(&key_len.to_be_bytes());
        buf.extend_from_slice(&value_len.to_be_bytes());
        buf.extend_from_slice(&r.timestamp.to_be_bytes());
        buf.extend_from_slice(tombstone);
        buf.extend_from_slice(&r.key);
        buf.extend_from_slice(&r.value);
        self.file.write_all(&buf)?;
        Ok(())
    }

    //function for building index
    fn build_index(content: &[u8]) -> HashMap<Vec<u8>, IndexEntry> {
        let mut m: HashMap<Vec<u8>, IndexEntry> = HashMap::new();
        let mut offset = 0;
        while offset < content.len() {
            let (rec, next_offset) = Self::read_record(content, offset);
            if rec.tombstone == 1 {
                m.remove(&rec.key);
                offset = next_offset;
            } else {
                let value_start = next_offset - rec.value.len();
                m.insert(
                    rec.key,
                    IndexEntry {
                        value_start,
                        value_len: rec.value.len(),
                        timestamp: rec.timestamp,
                    },
                );
                offset = next_offset;
            }
        }
        return m;
    }

    // private read function
    fn read_record(content: &[u8], offset: usize) -> (Record, usize) {
        //offset(start point) ->HEADER_SIZE(headers)
        // key -> HEADER_SIZE ... 27
        //value -> 27...30
        //next record will start from offset..29)(30
        let key_len = u64::from_be_bytes(content[offset..offset + 8].try_into().unwrap()) as usize; //0->8
        let value_len =
            u64::from_be_bytes(content[offset + 8..offset + 16].try_into().unwrap()) as usize; //8->16
        let timestamp = u64::from_be_bytes(content[offset + 16..offset + 24].try_into().unwrap()); //16->24
        let tombstone = content[offset + 24];
        let key_start = offset + HEADER_SIZE;
        let value_start = key_start + key_len;
        let key = content[key_start..value_start].to_vec();
        let value = content[value_start..value_start + value_len].to_vec();

        return (
            Record {
                key,
                value,
                timestamp,
                tombstone,
            },
            value_start + value_len,
        );
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[cfg(test)]
mod tests{
    use std::vec;

use super::*;
    #[test]
    fn test_storage(){
        let path = "test_db.txt";
        let mut store = FileStore::open(path).unwrap();
        store.put(&[1, 2, 3], &[3, 4, 5]).unwrap();
        assert_eq!(store.get(&[1, 2, 3]).unwrap(), Some([3, 4, 5].to_vec()));
    }

}