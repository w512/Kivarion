//! Something of the client that has to outlast a lock: sealed with the key of
//! the database it belongs to, at the same cost to guess. It is a small KDBX
//! file of its own, so there is no second kind of encryption to get wrong.
use super::*;

const TEXT: &str = "text";

/// Text and files, in this order again when they come back.
#[derive(Default)]
pub struct Parcel {
    pub text: Zeroizing<Vec<u8>>,
    pub files: Vec<Zeroizing<Vec<u8>>>,
}

impl Session {
    /// Changes nothing in the session. Takes the time of a key derivation.
    pub fn seal(&self, parcel: Parcel) -> Result<Vec<u8>> {
        let (config, key) = match &*self.shared.state.lock().map_err(|_| Error::Closed)? {
            State::Ready(w) => (w.db.config.clone(), w.key.clone().ok_or(Error::ReadOnly)?),
            _ => return Err(Error::Closed),
        };
        let mut db = Database::with_config(config);
        db.upgrade().map_err(|_| Error::Format)?;
        let mut root = db.root_mut();
        let mut entry = root.add_entry();
        // Attachments, because XML cannot hold every character.
        let mut add = |name: String, mut data: Zeroizing<Vec<u8>>| {
            entry.add_attachment(name, Value::protected(std::mem::take(&mut *data)));
        };
        add(TEXT.into(), parcel.text);
        for (i, data) in parcel.files.into_iter().enumerate() {
            add(i.to_string(), data);
        }
        let mut bytes = vec![];
        db.save(&mut bytes, key).map_err(|_| Error::Verification)?;
        Ok(bytes)
    }

    /// Opens what a session of the same database sealed with the same key.
    pub fn unseal(&self, bytes: &[u8]) -> Result<Parcel> {
        let key = match &*self.shared.state.lock().map_err(|_| Error::Closed)? {
            State::Ready(w) => w.key.clone().ok_or(Error::ReadOnly)?,
            _ => return Err(Error::Closed),
        };
        let db = decode(bytes, key)?;
        let entry = db.iter_all_entries().next().ok_or(Error::Corrupt)?;
        let read = |name: &str| {
            let file = entry.attachment_by_name(name)?;
            Some(Zeroizing::new(file.data.get().clone()))
        };
        Ok(Parcel {
            text: read(TEXT).ok_or(Error::Corrupt)?,
            files: (0..).map_while(|i: usize| read(&i.to_string())).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parcel_opens_only_with_the_key_of_its_database() {
        let create = |password: &str| {
            let session = Session::default();
            session.create("Test".into(), password.into()).unwrap();
            session
        };
        let session = create("123");
        let before = session.save_status().unwrap().revision;
        let secret = "correct horse \u{0}\u{1}\u{fffe} 🔑".as_bytes().to_vec();
        let files = [vec![], secret.clone(), vec![7; 100_000]].map(Zeroizing::new);
        let parcel = || Parcel {
            text: Zeroizing::new(secret.clone()),
            files: files.to_vec(),
        };
        let sealed = session.seal(parcel()).unwrap();
        let has = |part: &[u8]| sealed.windows(part.len()).any(|w| w == part);
        assert!(!has(b"correct horse") && !has(&[7; 16]));
        assert_eq!(session.save_status().unwrap().revision, before);
        assert_eq!(session.search("").unwrap().len(), 0);

        // Another session, as after a lock.
        session.lock();
        assert_eq!(session.seal(parcel()).err(), Some(Error::Closed));
        assert_eq!(session.unseal(&sealed).err(), Some(Error::Closed));
        let opened = create("123").unseal(&sealed).unwrap();
        assert!(*opened.text == secret && opened.files == files);
        let other = create("124");
        assert_eq!(other.unseal(&sealed).err(), Some(Error::Credentials));
        let mut damaged = sealed.clone();
        *damaged.last_mut().unwrap() ^= 1;
        assert!(create("123").unseal(&damaged).is_err());
    }
}
