//! Where a sealed verdict keeps what a step brought besides its result: a
//! software inventory (design 0036) and the report of a look at a disk (AU
//! contract item 16). The document itself is at the top of the evidence, what
//! it was made from is with the other files of the step.

use crate::audit::Look;
use crate::evidence::Staging;

/// The step that brings it.
pub(super) struct KeptAt<'a> {
    pub(super) staging: &'a Staging,
    /// The execution, when the check is executed more than once.
    pub(super) run: Option<u32>,
    pub(super) index: u32,
    /// The target, when the check has several.
    pub(super) target: Option<&'a str>,
}

impl KeptAt<'_> {
    /// Returns where the inventory is in the evidence.
    pub(super) fn keep(
        &self,
        document: &[u8],
        raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<String> {
        self.keep_beside("sbom", raw)?;
        self.keep_on_top("sbom", "cdx.json", document)
    }

    /// The same for a look at a disk: `report`, byte for byte as the reader
    /// wrote it, when there is one; and what goes with it in any case.
    pub(super) fn keep_look(
        &self,
        look: &Look,
        report: Option<&[u8]>,
    ) -> std::io::Result<Option<String>> {
        self.keep_beside("audit", &look.files())?;
        report
            .map(|report| self.keep_on_top("audit", "json", report))
            .transpose()
    }

    fn keep_beside(&self, what: &str, files: &[(String, Vec<u8>)]) -> std::io::Result<()> {
        let steps = match self.run {
            Some(run) => format!("steps/run-{run}"),
            None => "steps".to_string(),
        };
        for (name, bytes) in files {
            self.staging
                .write(&format!("{steps}/{}/{what}/{name}", self.index), bytes)?;
        }
        Ok(())
    }

    fn keep_on_top(&self, what: &str, ending: &str, document: &[u8]) -> std::io::Result<String> {
        let above = match self.run {
            Some(run) => format!("run-{run}/"),
            None => String::new(),
        };
        let file = match self.target {
            Some(target) => format!("{above}{what}.{target}.{ending}"),
            None => format!("{above}{what}.{ending}"),
        };
        self.staging.write(&file, document)?;
        Ok(file)
    }
}

/// The file for what the checker was asked in the step kept in `dir`:
/// numbered in a step that asks more than once.
pub(super) fn transcript_name(dir: &str, asked: Option<u32>) -> String {
    match asked {
        Some(number) => format!("{dir}/sbom/checker-{number}.json"),
        None => format!("{dir}/checker.json"),
    }
}
