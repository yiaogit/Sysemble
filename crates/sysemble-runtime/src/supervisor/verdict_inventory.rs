//! Where a sealed verdict keeps a software inventory (design 0036): the
//! CycloneDX file at the top of the evidence, the raw answers it was made
//! from with the other files of the step.

use crate::evidence::Staging;

/// The step that takes the inventory.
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
        let (above, steps) = match self.run {
            Some(run) => (format!("run-{run}/"), format!("steps/run-{run}")),
            None => (String::new(), "steps".to_string()),
        };
        for (name, bytes) in raw {
            self.staging
                .write(&format!("{steps}/{}/sbom/{name}", self.index), bytes)?;
        }
        let file = match self.target {
            Some(target) => format!("{above}sbom.{target}.cdx.json"),
            None => format!("{above}sbom.cdx.json"),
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
