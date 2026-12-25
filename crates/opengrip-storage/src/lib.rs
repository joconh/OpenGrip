pub mod dump;
pub mod git;
pub mod history;
pub mod keychain;
pub mod plugins;
pub mod scripts;
pub mod store;
pub mod transfer;
pub mod updater;
pub mod xlsx;

pub use dump::{
    DumpOptions, ImportColumnMapping, ImportParseOptions, NativeDumpCommand, NativeDumpTools,
    ParsedImportData, build_import_inserts, build_import_inserts_mapped, build_native_dump_command,
    build_sql_dump, detect_native_dump_tools, infer_create_table_sql,
    infer_create_table_sql_mapped, map_column_type, parse_import_file,
    parse_import_file_with_options, sort_tables_by_fk_dependencies, write_sql_dump_footer,
    write_sql_dump_header, write_sql_dump_table_chunk, write_sql_dump_table_ddl,
};
pub use git::{
    GitFileStatus, GitRepoStatus, git_checkout_branch, git_diff_file, git_discard_file,
    git_list_branches, git_repo_root, git_stage_and_commit, git_stage_file, git_status,
    git_unstage_file,
};
pub use plugins::{
    CustomExportTemplate, DialectExtension, OpenGripPlugin, default_plugins_dir,
    install_sample_plugin, load_plugins, render_plugin_template,
};
pub use updater::{
    GITHUB_LATEST_RELEASE_API_URL, GITHUB_RELEASES_PAGE_URL, SemVer, UpdateCheckResult,
    is_newer_version, parse_github_release_json,
};
pub use xlsx::{parse_xlsx_bytes, parse_xlsx_file, write_xlsx_bytes, write_xlsx_file};

pub use history::{AiHistoryEntry, NewAiHistoryEntry, NewHistoryEntry, QueryHistoryEntry};
pub use keychain::{
    LocalEncryptedVault, MemorySecretStore, PasswordStorageBackend, SecretStore,
    SwitchableSecretStore,
};
pub use scripts::{
    SavedScript, default_scratches_dir, default_scripts_dir, list_scratches, list_scripts,
    next_scratch_path, read_script, rename_scratch_extension, write_script,
};
pub use store::{CachedConnectionMetadata, SavedConsole, SavedSnippet, WorkspaceStore};
pub use transfer::{
    ConnectionExportBundle, DataGripImportResult, DetectedDataGripDir, detect_datagrip_dirs,
    export_connections_json, import_connections_json, import_from_datagrip_path,
    jdbc_url_to_connection,
};
