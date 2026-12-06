// SPDX-License-Identifier: MPL-2.0

use std::ops::ControlFlow;

use chrono::Local;
use iced::Task;

use kotodama_core::storage::{db::KotodamaDb, export};
use crate::ui::messages::Message;
use crate::ui::state::{KotodamaApp, run_blocking};

impl KotodamaApp {
    pub(crate) fn handle_dashboard_message(
        &mut self,
        message: Message,
    ) -> ControlFlow<Task<Message>, Message> {
        match message {
            Message::ExportCsvRequested => {
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error(
                            "CSV Export Unavailable",
                            &err,
                            Some("Ensure your system data directory is accessible.".to_string()),
                        );
                        return ControlFlow::Break(Task::none());
                    }
                };

                return ControlFlow::Break(Task::perform(
                    async move {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Choose Folder for Kotodama CSV Exports")
                            .pick_folder()
                            .await;
                        let Some(folder) = picked else {
                            return Ok(None);
                        };
                        let output_dir = folder.path().to_path_buf();
                        run_blocking(move || {
                            let db = KotodamaDb::open(&db_path)?;
                            export::export_db_to_csv_directory(&db, &output_dir)
                        })
                        .await
                        .map(Some)
                    },
                    Message::CsvExportCompleted,
                ));
            }
            Message::CsvExportCompleted(result) => match result {
                Ok(Some(report)) => {
                    let dir_display = report.reviews_path.parent().map_or_else(
                        || report.reviews_path.display().to_string(),
                        |p| p.display().to_string(),
                    );
                    self.last_export_status = Some(format!(
                        "Exported CSV files to {dir_display} ({} reviews, {} kana rows, {} pitch rows).",
                        report.review_rows, report.kana_rows, report.pitch_rows
                    ));
                }
                Ok(None) => {}
                Err(err_msg) => {
                    self.report_error_message(
                        "CSV Export Failed",
                        err_msg,
                        Some("Choose a writable folder and retry exporting.".to_string()),
                    );
                }
            },
            Message::ExportJsonRequested => {
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error(
                            "JSON Export Unavailable",
                            &err,
                            Some("Ensure your system data directory is accessible.".to_string()),
                        );
                        return ControlFlow::Break(Task::none());
                    }
                };

                return ControlFlow::Break(Task::perform(
                    async move {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Export Kotodama Database as JSON")
                            .set_file_name("kotodama_export.json")
                            .add_filter("JSON", &["json"])
                            .save_file()
                            .await;
                        let Some(file) = picked else {
                            return Ok(None);
                        };
                        let out_path = file.path().to_path_buf();
                        run_blocking(move || {
                            let db = KotodamaDb::open(&db_path)?;
                            export::export_db_to_json(&db, &out_path)?;
                            Ok(out_path)
                        })
                        .await
                        .map(Some)
                    },
                    Message::JsonExportCompleted,
                ));
            }
            Message::JsonExportCompleted(result) => match result {
                Ok(Some(path)) => {
                    self.last_export_status =
                        Some(format!("Exported full JSON snapshot to {}.", path.display()));
                }
                Ok(None) => {}
                Err(err_msg) => {
                    self.report_error_message(
                        "JSON Export Failed",
                        err_msg,
                        Some("Choose a writable destination file and retry exporting.".to_string()),
                    );
                }
            },
            Message::DashboardRefreshRequested => {
                return ControlFlow::Break(self.launch_dashboard_refresh());
            }
            Message::DashboardLoaded(result) => {
                self.dashboard_state.is_loading = false;
                match result {
                    Ok(mut snapshot) => {
                        snapshot.streak.daily_goal = self.settings.daily_goal;
                        self.streak = snapshot.streak.clone();

                        if let Some(selected_kana) = &self.dashboard_state.selected_kana
                            && !snapshot
                                .kana_stats
                                .iter()
                                .any(|stats| &stats.kana == selected_kana)
                        {
                            self.dashboard_state.selected_kana = None;
                        }
                        if let Some(selected_card_id) = self.dashboard_state.selected_pitch_card_id
                            && !snapshot
                                .card_pitch_summaries
                                .iter()
                                .any(|summary| summary.card_id == selected_card_id)
                        {
                            self.dashboard_state.selected_pitch_card_id = None;
                        }

                        self.dashboard_state.snapshot = snapshot;
                        self.dashboard_state.has_loaded = true;
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Dashboard Refresh Failed",
                            err_msg,
                            Some("Ensure your local Kotodama database is accessible and click Refresh.".to_string()),
                        );
                    }
                }
            }
            Message::DashboardSelectTimeRange(range) => {
                self.dashboard_state.time_range = range;
            }
            Message::DashboardSelectKanaSort(order) => {
                self.dashboard_state.kana_sort = order;
            }
            Message::DashboardKanaFilterChanged(query) => {
                self.dashboard_state.kana_filter = query;
            }
            Message::DashboardSelectKana(kana) => {
                self.dashboard_state.selected_kana = kana;
            }
            Message::DashboardPitchCardFilterChanged(query) => {
                self.dashboard_state.pitch_card_filter = query;
            }
            Message::DashboardSelectPitchCard(card_id) => {
                self.dashboard_state.selected_pitch_card_id = card_id;
            }
            other => return ControlFlow::Continue(other),
        }
        ControlFlow::Break(Task::none())
    }

    pub(crate) fn launch_dashboard_refresh(&mut self) -> Task<Message> {
        let db_path = match self.resolve_db_path() {
            Ok(path) => path,
            Err(err) => {
                self.report_warning(
                    "Dashboard Refresh Unavailable",
                    format!("{err:#}"),
                    Some("Ensure your system data directory is writable.".to_string()),
                );
                return Task::none();
            }
        };

        let today = Local::now().date_naive();
        self.dashboard_state.is_loading = true;
        Task::perform(
            run_blocking(move || KotodamaDb::open(&db_path)?.load_dashboard_snapshot_for_date(today)),
            Message::DashboardLoaded,
        )
    }
}
