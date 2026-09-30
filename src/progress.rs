use crate::model::ObjectType;
use crate::repository::DiscoveredObject;
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use std::time::Duration;

const SPINNER_TICKS: &str = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";

pub struct ProgressPresenter {
    multi_progress: MultiProgress,
}

impl ProgressPresenter {
    #[must_use]
    pub fn new(multi_progress: MultiProgress) -> Self {
        Self { multi_progress }
    }

    pub fn header(&self, version: &str) {
        let _ = self.multi_progress.println(format!("oradoc  {version}"));
        let _ = self
            .multi_progress
            .println("─────────────────────────────────────────────");
    }

    pub fn stage(&self, message: impl Into<String>) -> StageProgress {
        let progress = self.multi_progress.add(ProgressBar::new_spinner());
        progress.set_style(
            ProgressStyle::with_template("{spinner:.cyan} {msg}")
                .expect("static progress template is valid")
                .tick_chars(SPINNER_TICKS),
        );
        progress.set_message(message.into());
        progress.enable_steady_tick(Duration::from_millis(100));
        StageProgress { progress }
    }

    #[must_use]
    pub fn start_ddl(&self, total: u64) -> DdlProgress {
        let progress = self.multi_progress.add(ProgressBar::new(total));
        progress.set_style(
            ProgressStyle::with_template(
                "{spinner:.cyan} Extracting DDL  {pos}/{len} ({percent}%) · {per_sec} · ETA {eta} · {msg}",
            )
            .expect("static progress template is valid")
            .progress_chars("━━╸"),
        );
        DdlProgress { progress }
    }
}

pub struct StageProgress {
    progress: ProgressBar,
}

impl StageProgress {
    pub fn finish_with_message(&self, message: impl Into<String>) {
        self.progress
            .finish_with_message(format!("✓ {}", message.into()));
    }

    pub fn finish_and_clear(&self) {
        self.progress.finish_and_clear();
    }
}

pub struct DdlProgress {
    progress: ProgressBar,
}

impl DdlProgress {
    pub fn update(&self, object: &DiscoveredObject) {
        self.progress
            .set_message(format!("current: {}", format_object_label(object)));
        self.progress.inc(1);
    }

    pub fn finish(self, message: impl Into<String>) {
        self.progress
            .finish_with_message(format!("✓ {}", message.into()));
    }
}

#[must_use]
pub fn format_object_label(object: &DiscoveredObject) -> String {
    format!(
        "{}.{} {}",
        object.key.owner,
        object.object_type_name(),
        object.key.name
    )
}

#[must_use]
pub fn format_progress_details(completed: u64, total: u64, rate: f64, eta_seconds: u64) -> String {
    let percent = completed.saturating_mul(100).checked_div(total).unwrap_or(0);
    let eta = if eta_seconds == 0 {
        "--".to_string()
    } else {
        format_duration(eta_seconds)
    };
    format!(
        "{} / {} ({percent}%) · {rate:.1} objects/s · ETA {eta}",
        group_count(completed),
        group_count(total),
    )
}

fn group_count(value: u64) -> String {
    let digits = value.to_string();
    let first = digits.len() % 3;
    let mut result = String::with_capacity(digits.len() + digits.len() / 3);
    if first != 0 {
        result.push_str(&digits[..first]);
    }
    for (index, chunk) in digits.as_bytes()[first..].chunks(3).enumerate() {
        if first != 0 || index > 0 {
            result.push(',');
        }
        result.push_str(std::str::from_utf8(chunk).expect("digits are valid UTF-8"));
    }
    result
}

fn format_duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes == 0 {
        format!("{seconds}s")
    } else {
        format!("{minutes}m {seconds:02}s")
    }
}

trait ObjectLabel {
    fn object_type_name(&self) -> &'static str;
}

impl ObjectLabel for DiscoveredObject {
    fn object_type_name(&self) -> &'static str {
        match self.object_type {
            ObjectType::Table => "TABLE",
            ObjectType::View => "VIEW",
            ObjectType::Function => "FUNCTION",
            ObjectType::Procedure => "PROCEDURE",
            ObjectType::Package => "PACKAGE",
            ObjectType::Index => "INDEX",
            ObjectType::Trigger => "TRIGGER",
            ObjectType::Synonym => "SYNONYM",
            _ => "OBJECT",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ObjectKey;

    #[test]
    fn formats_object_with_owner_type_and_name() {
        let object = DiscoveredObject::new(
            ObjectKey::new("HR", "EMPLOYEES"),
            ObjectType::Table,
            "VALID",
        );

        assert_eq!(format_object_label(&object), "HR.TABLE EMPLOYEES");
    }

    #[test]
    fn formats_progress_details_with_rate_and_eta() {
        assert_eq!(
            format_progress_details(3_906, 9_686, 20.5969, 280),
            "3,906 / 9,686 (40%) · 20.6 objects/s · ETA 4m 40s"
        );
    }

    #[test]
    fn formats_zero_total_without_invalid_percentage() {
        assert_eq!(
            format_progress_details(0, 0, 0.0, 0),
            "0 / 0 (0%) · 0.0 objects/s · ETA --"
        );
    }
}
