pub mod bus;
pub mod coordinator;
pub mod dictation;
pub mod edit_learning;
pub mod history_worker;
pub mod installer_svc;
pub mod meeting_svc;
pub mod supervisor;
pub mod vault_repo;
pub mod voice_operation;

use crate::domain::AppConfig;
use std::path::PathBuf;

/// Autonomous backend services plus the shared UI event/config bus.
pub struct AppState {
    pub bus: bus::AppEventBus,
    pub dictation: dictation::DictationService,
    pub edit_learning: edit_learning::EditLearningService,
    pub meeting: meeting_svc::MeetingService,
    pub engines: supervisor::EngineSupervisor,
    pub assets: installer_svc::AssetInstallerService,
    pub repo: vault_repo::VaultRepositoryService,
}

impl AppState {
    pub fn new(
        config: AppConfig,
        data_dir: PathBuf,
        logs_dir: PathBuf,
        meetings_dir: PathBuf,
        today_log_path: String,
        setup_required: bool,
    ) -> Self {
        Self {
            bus: bus::AppEventBus::new(config, data_dir, today_log_path, setup_required),
            dictation: dictation::DictationService::new(),
            edit_learning: edit_learning::EditLearningService::new(),
            meeting: meeting_svc::MeetingService::new(),
            engines: supervisor::EngineSupervisor::new(),
            assets: installer_svc::AssetInstallerService::new(),
            repo: vault_repo::VaultRepositoryService::new(logs_dir, meetings_dir),
        }
    }
}
