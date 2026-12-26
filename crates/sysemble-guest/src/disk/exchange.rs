//! The disk on which the job comes and the answer goes back
//! (`sysemble_audit::job`).

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::Path;

use sysemble_audit::job::{
    answer_length, answer_to_disk, AnswerFile, Job, ANSWER_AT, ERROR_FILE, HEAD,
};

pub struct Exchange(File);

impl Exchange {
    pub fn open(path: &Path) -> Result<Exchange, String> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map(Exchange)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))
    }

    pub fn job(&self) -> Result<Job, String> {
        let mut bytes = vec![0u8; ANSWER_AT as usize];
        self.0
            .read_exact_at(&mut bytes, 0)
            .map_err(|error| format!("no job: {error}"))?;
        Job::from_disk(&bytes)
    }

    /// Whether there is an answer already.
    pub fn answered(&self) -> bool {
        let mut head = [0u8; HEAD];
        self.0.read_exact_at(&mut head, ANSWER_AT).is_ok() && answer_length(&head).is_ok()
    }

    /// Write the files, or why there are none, and wait until they are there.
    pub fn answer(&self, files: Result<Vec<AnswerFile>, String>) -> Result<(), String> {
        let bytes = files
            .and_then(|files| answer_to_disk(&files))
            .or_else(|why| answer_to_disk(&[error_file(&why)]))?;
        self.0
            .write_all_at(&bytes, ANSWER_AT)
            .and_then(|()| self.0.sync_all())
            .map_err(|error| format!("the answer cannot be written: {error}"))
    }
}

fn error_file(why: &str) -> AnswerFile {
    AnswerFile {
        name: ERROR_FILE.to_string(),
        bytes: serde_json::json!({ "error": why }).to_string().into_bytes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysemble_audit::job::{answer_from_disk, EXCHANGE_BYTES, JOB_VERSION, REPORT_FILE};

    struct Paper(std::path::PathBuf);

    impl Paper {
        /// An empty exchange disk, as a file.
        fn new(name: &str) -> Paper {
            let path = std::env::temp_dir()
                .join(format!("sysemble-exchange-{name}-{}", std::process::id()));
            File::create(&path)
                .unwrap()
                .set_len(EXCHANGE_BYTES)
                .unwrap();
            Paper(path)
        }

        fn answer(&self) -> Vec<AnswerFile> {
            let disk = std::fs::read(&self.0).unwrap();
            assert_eq!(disk.len() as u64, EXCHANGE_BYTES);
            answer_from_disk(&disk[ANSWER_AT as usize..]).unwrap()
        }
    }

    impl Drop for Paper {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_job_is_read_and_its_answer_stands_behind_it() {
        let paper = Paper::new("both");
        let job = Job {
            version: JOB_VERSION,
            system: None,
            openscap: None,
            exam: true,
            draw: None,
            draft: false,
        };
        let exchange = Exchange::open(&paper.0).unwrap();
        assert!(exchange.job().unwrap_err().contains("nothing was written"));
        exchange.0.write_all_at(&job.to_disk().unwrap(), 0).unwrap();
        assert_eq!(exchange.job().unwrap(), job);
        assert!(!exchange.answered());
        let report = AnswerFile {
            name: REPORT_FILE.to_string(),
            bytes: b"{}".to_vec(),
        };
        exchange.answer(Ok(vec![report.clone()])).unwrap();
        assert_eq!(paper.answer(), [report]);
        assert!(exchange.answered());
        assert_eq!(exchange.job().unwrap(), job, "the job is still there");
    }

    #[test]
    fn what_went_wrong_is_an_answer_too() {
        let paper = Paper::new("error");
        let exchange = Exchange::open(&paper.0).unwrap();
        exchange
            .answer(Err("the disk is \"empty\"".to_string()))
            .unwrap();
        let files = paper.answer();
        assert_eq!(files[0].name, ERROR_FILE);
        assert_eq!(files[0].bytes, br#"{"error":"the disk is \"empty\""}"#);
        // Also an answer that cannot be written down as it is.
        let bad = AnswerFile {
            name: "../x".to_string(),
            bytes: Vec::new(),
        };
        exchange.answer(Ok(vec![bad])).unwrap();
        assert_eq!(paper.answer()[0].name, ERROR_FILE);
    }

    #[test]
    fn a_disk_too_small_for_a_job_says_so() {
        let paper = Paper::new("small");
        OpenOptions::new()
            .write(true)
            .open(&paper.0)
            .unwrap()
            .set_len(512)
            .unwrap();
        let exchange = Exchange::open(&paper.0).unwrap();
        assert!(exchange.job().unwrap_err().starts_with("no job:"));
    }
}
