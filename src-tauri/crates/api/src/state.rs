use std::path::PathBuf;
use std::sync::Arc;

use crate::db::Db;
use crate::error::ApiResult;
use crate::plugins::auth::{AllowAll, Authenticator};
use crate::services::calendar::CalendarService;
use crate::services::crypto::CryptoService;
use crate::services::file_boards::FileBoardsService;
use crate::services::file_storage::{Disk, FileStorageService, RealDisk};
use crate::services::files_settings::FilesSettingsService;
use crate::services::github::{GithubService, SyncLogger, TracingLogger};
use crate::services::github_client::{GithubApi, GithubClient};
use crate::services::goals::GoalsService;
use crate::services::google::GoogleService;
use crate::services::google_auth_client::{GoogleAuthApi, GoogleAuthClient, GoogleCredentials};
use crate::services::google_calendar::GoogleCalendarService;
use crate::services::google_calendar_client::{GoogleCalendarApi, GoogleCalendarClient};
use crate::services::habits::HabitsService;
use crate::services::links::LinksService;
use crate::services::mood::MoodService;
use crate::services::pages::PagesService;
use crate::services::projects::ProjectsService;
use crate::services::stats::StatsService;
use crate::services::tasks::TasksService;
use crate::services::thoughts::ThoughtsService;

/// `AppOptions`: what `buildApp` receives. `None` picks the production default.
pub struct AppOptions {
    pub db: Db,
    /// Uploads default to `<data_dir>/uploads`.
    pub data_dir: PathBuf,
    pub crypto: CryptoService,
    /// Default: `GithubClient::new()`.
    pub github_client: Option<Arc<dyn GithubApi>>,
    /// Default: `GoogleAuthClient::new()`.
    pub google_client: Option<Arc<dyn GoogleAuthApi>>,
    /// The OAuth client. Default: `GoogleCredentials::built_in()`; `None` leaves
    /// Google Calendar unavailable.
    pub google_credentials: Option<GoogleCredentials>,
    /// Default: `GoogleCalendarClient::new()`.
    pub google_calendar_client: Option<Arc<dyn GoogleCalendarApi>>,
    /// The address `start_server` listens on (`RunningServer.url`). Google sends the
    /// browser back to it, so it never comes from a request. Default: none, and
    /// `POST /google/connect` fails.
    pub server_url: Option<String>,
    /// Default: `AllowAll`.
    pub authenticator: Option<Arc<dyn Authenticator>>,
    /// Default: `RealDisk`.
    pub disk: Option<Arc<dyn Disk>>,
    /// Default: `TracingLogger`.
    pub logger: Option<Arc<dyn SyncLogger>>,
}

impl AppOptions {
    pub fn new(db: Db, data_dir: impl Into<PathBuf>, crypto: CryptoService) -> Self {
        Self {
            db,
            data_dir: data_dir.into(),
            crypto,
            github_client: None,
            google_client: None,
            google_credentials: GoogleCredentials::built_in(),
            google_calendar_client: None,
            server_url: None,
            authenticator: None,
            disk: None,
            logger: None,
        }
    }
}

/// Everything the handlers share (`app.services` and the decorations of `buildApp`).
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub crypto: CryptoService,
    /// Shared with `file_boards` and `files_settings`, so a folder change applies to the next upload.
    pub storage: FileStorageService,
    /// Holds the pages' `.md` files; shared with `pages` and `files_settings`.
    pub pages_storage: FileStorageService,
    pub authenticator: Arc<dyn Authenticator>,
    pub tasks: TasksService,
    pub thoughts: ThoughtsService,
    pub links: LinksService,
    pub goals: GoalsService,
    pub calendar: CalendarService,
    pub mood: MoodService,
    pub habits: HabitsService,
    pub projects: ProjectsService,
    pub stats: StatsService,
    pub github: GithubService,
    pub google: GoogleService,
    pub google_calendar: GoogleCalendarService,
    /// See [`AppOptions::server_url`].
    pub server_url: Option<String>,
    pub file_boards: FileBoardsService,
    pub files_settings: FilesSettingsService,
    pub pages: PagesService,
}

impl AppState {
    /// Builds the services, then runs `files_settings.load()`, `file_boards.purge_deleted()` and
    /// `pages.purge_temp_files()`.
    pub async fn new(options: AppOptions) -> ApiResult<Self> {
        let AppOptions {
            db,
            data_dir,
            crypto,
            github_client,
            google_client,
            google_credentials,
            google_calendar_client,
            server_url,
            authenticator,
            disk,
            logger,
        } = options;
        let disk = disk.unwrap_or_else(|| Arc::new(RealDisk));
        let storage = FileStorageService::with_disk(data_dir.join("uploads"), disk);
        let pages_storage = storage.at(data_dir.join("pages"));
        let github = GithubService::new(
            db.clone(),
            github_client.unwrap_or_else(|| Arc::new(GithubClient::new())),
            crypto.clone(),
            logger.unwrap_or_else(|| Arc::new(TracingLogger)),
        );
        let google = GoogleService::new(
            db.clone(),
            google_client.unwrap_or_else(|| Arc::new(GoogleAuthClient::new())),
            google_credentials,
            crypto.clone(),
        );
        let google_calendar = GoogleCalendarService::new(
            db.clone(),
            google.clone(),
            google_calendar_client.unwrap_or_else(|| Arc::new(GoogleCalendarClient::new())),
        );
        let state = Self {
            tasks: TasksService::new(db.clone()),
            thoughts: ThoughtsService::new(db.clone()),
            links: LinksService::new(db.clone()),
            goals: GoalsService::new(db.clone()),
            calendar: CalendarService::with_wake(db.clone(), google_calendar.wake()),
            mood: MoodService::new(db.clone()),
            habits: HabitsService::new(db.clone()),
            projects: ProjectsService::new(db.clone()),
            stats: StatsService::new(db.clone()),
            github,
            google,
            google_calendar,
            server_url,
            file_boards: FileBoardsService::new(db.clone(), storage.clone()),
            files_settings: FilesSettingsService::new(
                db.clone(),
                storage.clone(),
                storage.root(),
                pages_storage.clone(),
            ),
            pages: PagesService::new(db.clone(), pages_storage.clone()),
            pages_storage,
            authenticator: authenticator.unwrap_or_else(|| Arc::new(AllowAll)),
            storage,
            crypto,
            db,
        };
        state.files_settings.load().await?;
        state.file_boards.purge_deleted().await?;
        state.pages.purge_temp_files().await;
        Ok(state)
    }
}
