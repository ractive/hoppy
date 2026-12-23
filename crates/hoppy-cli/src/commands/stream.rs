use crate::auth;
use crate::cli::{
    OutputFormat, StreamAction, StreamCaptionAction, StreamCollectionAction, StreamLibraryAction,
    StreamLibraryReferrerAction, StreamLibraryWatermarkAction, StreamResolutionsAction,
    StreamVideoAction,
};
use crate::commands::stream_tus;
use crate::date;
use crate::output::{self, PaginatedListJson};
use crate::progress;
use crate::redact::{RedactConfig, placeholder, redact_secrets_in_json};
use anyhow::{Context as _, Result, bail};
use bunny_net_api::core::types::{CreateVideoLibrary, UpdateVideoLibrary, VideoLibrary};
use bunny_net_api::core::{CoreClient, is_scoped_api_key};
use bunny_net_api::stream::types::{Chapter, Collection, MetaTag, Moment, Video};
use bunny_net_api::stream::{
    CreateCollection, CreateVideo, EncoderOutputCodec, FetchVideo, ResolutionsCleanupModel,
    SmartGenerateSettings, StreamCleanupResolutions, StreamClient, TranscribeSettings, TusUploader,
    UpdateCollection, UpdateVideo, VideoUploadOptions,
};
use std::io::{self, BufRead, Write};
use tokio_util::io::ReaderStream;

// ---------------------------------------------------------------------------
// Display structs — Video Libraries
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, tabled::Tabled)]
struct VideoLibraryRow {
    #[tabled(rename = "ID")]
    id: i64,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Videos")]
    video_count: i64,
    #[tabled(rename = "Storage")]
    storage_usage: i64,
    #[tabled(rename = "Created")]
    date_created: String,
}

impl From<&VideoLibrary> for VideoLibraryRow {
    fn from(l: &VideoLibrary) -> Self {
        Self {
            id: l.id,
            name: l.name.clone(),
            video_count: l.video_count,
            storage_usage: l.storage_usage,
            date_created: l.date_created.clone(),
        }
    }
}

#[derive(serde::Serialize, tabled::Tabled)]
struct VideoLibraryDetail {
    #[tabled(rename = "ID")]
    id: i64,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Videos")]
    video_count: i64,
    #[tabled(rename = "Traffic")]
    traffic_usage: i64,
    #[tabled(rename = "Storage")]
    storage_usage: i64,
    #[tabled(rename = "Pull Zone ID")]
    pull_zone_id: i64,
    #[tabled(rename = "Storage Zone ID")]
    storage_zone_id: i64,
    #[tabled(rename = "Resolutions")]
    enabled_resolutions: String,
    #[tabled(rename = "Watermark")]
    has_watermark: bool,
    #[tabled(rename = "MP4 Fallback")]
    enable_mp4_fallback: bool,
    #[tabled(rename = "Created")]
    date_created: String,
    /// Sensitive — redacted unless `--reveal` is set.
    #[serde(rename = "ApiKey")]
    #[tabled(rename = "API Key")]
    api_key: String,
    /// Sensitive — redacted unless `--reveal` is set.
    #[serde(rename = "ReadOnlyApiKey")]
    #[tabled(rename = "Read-Only API Key")]
    read_only_api_key: String,
}

impl VideoLibraryDetail {
    fn from_library(l: &VideoLibrary, redact_cfg: &RedactConfig) -> Self {
        let render_secret = |raw: &str| {
            if redact_cfg.reveal_field() {
                raw.to_owned()
            } else {
                placeholder(raw)
            }
        };
        Self {
            id: l.id,
            name: l.name.clone(),
            video_count: l.video_count,
            traffic_usage: l.traffic_usage,
            storage_usage: l.storage_usage,
            pull_zone_id: l.pull_zone_id,
            storage_zone_id: l.storage_zone_id,
            enabled_resolutions: l.enabled_resolutions.as_deref().unwrap_or("-").to_owned(),
            has_watermark: l.has_watermark,
            enable_mp4_fallback: l.enable_mp4_fallback,
            date_created: l.date_created.clone(),
            api_key: render_secret(&l.api_key),
            read_only_api_key: render_secret(&l.read_only_api_key),
        }
    }
}

// ---------------------------------------------------------------------------
// Display structs — Videos
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, tabled::Tabled)]
struct VideoRow {
    #[tabled(rename = "GUID")]
    guid: String,
    #[tabled(rename = "Title")]
    title: String,
    #[tabled(rename = "Status")]
    status: String,
    #[tabled(rename = "Length")]
    length: i32,
    #[tabled(rename = "Views")]
    views: i64,
    #[tabled(rename = "Storage")]
    storage_size: i64,
    #[tabled(rename = "Uploaded")]
    date_uploaded: String,
}

impl From<&Video> for VideoRow {
    fn from(v: &Video) -> Self {
        Self {
            guid: v.guid.clone(),
            title: v.title.clone(),
            status: v.status.to_string(),
            length: v.length,
            views: v.views,
            storage_size: v.storage_size,
            date_uploaded: v.date_uploaded.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Display structs — Collections
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, tabled::Tabled)]
struct CollectionRow {
    #[tabled(rename = "GUID")]
    guid: String,
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Videos")]
    video_count: i64,
    #[tabled(rename = "Size")]
    total_size: i64,
}

impl From<&Collection> for CollectionRow {
    fn from(c: &Collection) -> Self {
        Self {
            guid: c.guid.as_deref().unwrap_or("-").to_owned(),
            name: c.name.as_deref().unwrap_or("-").to_owned(),
            video_count: c.video_count,
            total_size: c.total_size,
        }
    }
}

// ---------------------------------------------------------------------------
// Handler
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub async fn handle(
    action: &StreamAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    yes: bool,
    quiet: bool,
    record: Option<&str>,
    redact_cfg: &RedactConfig,
) -> Result<()> {
    match action {
        StreamAction::Library { action } => {
            handle_library(
                action, format, debug, dry_run, yes, quiet, record, redact_cfg,
            )
            .await
        }
        StreamAction::Video { action } => {
            handle_video(
                action,
                format,
                debug,
                dry_run,
                yes,
                quiet,
                record,
                redact_cfg.reveal_all,
            )
            .await
        }
        StreamAction::Collection { action } => {
            handle_collection(
                action,
                format,
                debug,
                dry_run,
                yes,
                record,
                redact_cfg.reveal_all,
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_library(
    action: &StreamLibraryAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    yes: bool,
    quiet: bool,
    record: Option<&str>,
    redact_cfg: &RedactConfig,
) -> Result<()> {
    let opts = auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: redact_cfg.reveal_all,
    };
    let core = auth::core_client(&opts)?;

    match action {
        StreamLibraryAction::List {
            search,
            page,
            per_page,
            all,
        } => {
            if *all {
                const AUTO_PER_PAGE: u32 = 1000;
                let mut current_page: u32 = 1;
                let mut accumulated: Vec<VideoLibrary> = Vec::new();
                loop {
                    let result = core
                        .list_video_libraries(
                            Some(current_page),
                            Some(AUTO_PER_PAGE),
                            search.as_deref(),
                        )
                        .await?;
                    let has_more = result.has_more_items;
                    if let OutputFormat::Json = format {
                        accumulated.extend(result.items);
                    } else {
                        let rows: Vec<VideoLibraryRow> =
                            result.items.iter().map(VideoLibraryRow::from).collect();
                        output::print_data(&rows, format);
                    }
                    if !has_more {
                        break;
                    }
                    current_page += 1;
                }
                if let OutputFormat::Json = format {
                    let total = accumulated.len() as i64;
                    let envelope = PaginatedListJson {
                        items: &accumulated,
                        current_page: current_page as i64,
                        total_items: total,
                        has_more_items: false,
                    };
                    let mut value = serde_json::to_value(&envelope)
                        .context("failed to serialize video library list to JSON")?;
                    redact_secrets_in_json(&mut value, redact_cfg);
                    let json = serde_json::to_string_pretty(&value)
                        .context("failed to serialize to JSON")?;
                    println!("{json}");
                }
            } else {
                let result = core
                    .list_video_libraries(*page, *per_page, search.as_deref())
                    .await?;
                if let OutputFormat::Json = format {
                    let envelope = PaginatedListJson {
                        items: &result.items,
                        current_page: result.current_page,
                        total_items: result.total_items,
                        has_more_items: result.has_more_items,
                    };
                    let mut value = serde_json::to_value(&envelope)
                        .context("failed to serialize video library list to JSON")?;
                    redact_secrets_in_json(&mut value, redact_cfg);
                    let json = serde_json::to_string_pretty(&value)
                        .context("failed to serialize to JSON")?;
                    println!("{json}");
                } else {
                    let rows: Vec<VideoLibraryRow> =
                        result.items.iter().map(VideoLibraryRow::from).collect();
                    output::print_data(&rows, format);
                }
                if let Some(first) = result.items.first() {
                    output::hints::tip(&crate::hint_cmds::stream_video_list(first.id));
                }
            }
        }
        StreamLibraryAction::Get { id } => {
            let id = id.get();
            let lib = core.get_video_library(*id).await?;
            print_library(&lib, format, redact_cfg);
        }
        StreamLibraryAction::Create { name } => {
            let body = CreateVideoLibrary::new(name);
            let lib = core.create_video_library(&body).await?;
            print_library(&lib, format, redact_cfg);
        }
        StreamLibraryAction::Update {
            id,
            name,
            allow_direct_play,
            enable_mp4_fallback,
            has_watermark,
            enabled_resolutions,
            output_codecs,
            keep_original_files,
            jit_encoding_enabled,
            allow_early_play,
            player_key_color,
            captions_font_size,
            captions_font_color,
            captions_background,
            font_family,
            ui_language,
            controls,
            playback_speeds,
            vast_tag_url,
            custom_html,
            show_heatmap,
            remember_player_position,
            webhook_url,
            enable_token_authentication,
            enable_token_ip_verification,
            block_none_referrer,
            enable_drm,
            enable_transcribing,
            enable_transcribing_title_generation,
            enable_transcribing_description_generation,
            enable_transcribing_chapters_generation,
            enable_transcribing_moments_generation,
            transcribing_caption_languages,
            enable_content_tagging,
        } => {
            let id = id.get();
            let mut body = UpdateVideoLibrary::new();
            let mut any = false;
            macro_rules! set_opt {
                ($field:expr, $method:ident) => {
                    if let Some(v) = $field {
                        body = body.$method(v.clone());
                        any = true;
                    }
                };
            }
            macro_rules! set_copy {
                ($field:expr, $method:ident) => {
                    if let Some(v) = $field {
                        body = body.$method(*v);
                        any = true;
                    }
                };
            }
            set_opt!(name, name);
            set_copy!(allow_direct_play, allow_direct_play);
            set_copy!(enable_mp4_fallback, enable_mp4_fallback);
            set_copy!(has_watermark, has_watermark);
            set_opt!(enabled_resolutions, enabled_resolutions);
            set_opt!(output_codecs, output_codecs);
            set_copy!(keep_original_files, keep_original_files);
            set_copy!(jit_encoding_enabled, jit_encoding_enabled);
            set_copy!(allow_early_play, allow_early_play);
            set_opt!(player_key_color, player_key_color);
            set_copy!(captions_font_size, captions_font_size);
            set_opt!(captions_font_color, captions_font_color);
            set_opt!(captions_background, captions_background);
            set_opt!(font_family, font_family);
            set_opt!(ui_language, ui_language);
            set_opt!(controls, controls);
            set_opt!(playback_speeds, playback_speeds);
            set_opt!(vast_tag_url, vast_tag_url);
            set_opt!(custom_html, custom_html);
            set_copy!(show_heatmap, show_heatmap);
            set_copy!(remember_player_position, remember_player_position);
            set_opt!(webhook_url, webhook_url);
            set_copy!(enable_token_authentication, enable_token_authentication);
            set_copy!(enable_token_ip_verification, enable_token_ip_verification);
            set_copy!(block_none_referrer, block_none_referrer);
            set_copy!(enable_drm, enable_drm);
            set_copy!(enable_transcribing, enable_transcribing);
            set_copy!(
                enable_transcribing_title_generation,
                enable_transcribing_title_generation
            );
            set_copy!(
                enable_transcribing_description_generation,
                enable_transcribing_description_generation
            );
            set_copy!(
                enable_transcribing_chapters_generation,
                enable_transcribing_chapters_generation
            );
            set_copy!(
                enable_transcribing_moments_generation,
                enable_transcribing_moments_generation
            );
            if !transcribing_caption_languages.is_empty() {
                body = body.transcribing_caption_languages(transcribing_caption_languages.clone());
                any = true;
            }
            set_copy!(enable_content_tagging, enable_content_tagging);

            if !any {
                bail!(
                    "at least one update flag is required (e.g. --name, --enabled-resolutions, --webhook-url, --enable-drm; run `hoppy stream library update --help` for the full list)"
                );
            }
            let lib = core.update_video_library(*id, &body).await?;
            print_library(&lib, format, redact_cfg);
        }
        StreamLibraryAction::Delete { id } => {
            let id = id.get();
            if !yes {
                eprint!("Delete video library {id}? [y/N] ");
                io::stderr().flush()?;
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line)?;
                let answer = line.trim().to_lowercase();
                if answer != "y" && answer != "yes" {
                    eprintln!("Aborted.");
                    return Ok(());
                }
            }
            core.delete_video_library(*id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "stream-library",
                serde_json::json!({}),
                &format!("Deleted video library {id}"),
            );
        }
        StreamLibraryAction::ResetApiKey { id } => {
            let id = id.get();
            reset_library_key(&core, format, yes, redact_cfg, *id, false).await?;
        }
        StreamLibraryAction::ResetReadOnlyApiKey { id } => {
            let id = id.get();
            reset_library_key(&core, format, yes, redact_cfg, *id, true).await?;
        }
        StreamLibraryAction::Statistics {
            id,
            date_from,
            date_to,
            hourly,
            video_guid,
        } => {
            let id = id.get();
            let date_from = date::normalise_datetime_opt(date_from.as_deref())?;
            let date_to = date::normalise_datetime_opt(date_to.as_deref())?;
            let stream = resolve_stream_client(*id, &opts).await?;
            let stats = stream
                .get_library_statistics(
                    *id,
                    date_from.as_deref(),
                    date_to.as_deref(),
                    *hourly,
                    video_guid.as_deref(),
                )
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&stats).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                #[derive(serde::Serialize, tabled::Tabled)]
                struct Row {
                    #[tabled(rename = "Metric")]
                    metric: String,
                    #[tabled(rename = "Value")]
                    value: String,
                }
                // API returns -1 as a sentinel meaning "no data available".
                let engagement_display = if stats.engagement_score == -1 {
                    "N/A".to_owned()
                } else {
                    stats.engagement_score.to_string()
                };
                let rows = vec![Row {
                    metric: "Engagement Score".to_owned(),
                    value: engagement_display,
                }];
                output::print_data(&rows, format);
            }
        }
        StreamLibraryAction::Referrer { action } => {
            handle_library_referrer(&core, action, format).await?;
        }
        StreamLibraryAction::Watermark { action } => {
            handle_library_watermark(&core, action, format, quiet).await?;
        }
        StreamLibraryAction::Languages {} => {
            let langs = core.list_video_library_languages().await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&langs).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                #[derive(serde::Serialize, tabled::Tabled)]
                struct LangRow {
                    #[tabled(rename = "Code")]
                    code: String,
                    #[tabled(rename = "Name")]
                    name: String,
                    #[tabled(rename = "Transcribe Source")]
                    source: String,
                    #[tabled(rename = "Transcribe Target")]
                    target: String,
                }
                let rows: Vec<LangRow> = langs
                    .iter()
                    .map(|l| LangRow {
                        code: l.short_name.clone().unwrap_or_else(|| "-".to_owned()),
                        name: l.name.clone().unwrap_or_else(|| "-".to_owned()),
                        source: yes_no_dash(l.supported_for_transcription),
                        target: yes_no_dash(l.supports_transcribing),
                    })
                    .collect();
                output::print_data(&rows, format);
            }
        }
    }
    Ok(())
}

/// Render an `Option<bool>` as `yes` / `no` / `-` for table output.
fn yes_no_dash(v: Option<bool>) -> String {
    match v {
        Some(true) => "yes".to_owned(),
        Some(false) => "no".to_owned(),
        None => "-".to_owned(),
    }
}

async fn handle_library_referrer(
    core: &CoreClient,
    action: &StreamLibraryReferrerAction,
    format: OutputFormat,
) -> Result<()> {
    match action {
        StreamLibraryReferrerAction::Allow { id, value } => {
            let id = id.get();
            core.add_video_library_allowed_referrer(*id, value).await?;
            output::print_mutation_result(
                format,
                "allow",
                "stream-library-referrer",
                serde_json::json!({ "LibraryId": id, "Value": value }),
                &format!("Allowed referrer {value} on video library {id}"),
            );
        }
        StreamLibraryReferrerAction::RemoveAllowed { id, value } => {
            let id = id.get();
            core.remove_video_library_allowed_referrer(*id, value)
                .await?;
            output::print_mutation_result(
                format,
                "remove-allowed",
                "stream-library-referrer",
                serde_json::json!({ "LibraryId": id, "Value": value }),
                &format!("Removed allowed referrer {value} from video library {id}"),
            );
        }
        StreamLibraryReferrerAction::Block { id, value } => {
            let id = id.get();
            core.add_video_library_blocked_referrer(*id, value).await?;
            output::print_mutation_result(
                format,
                "block",
                "stream-library-referrer",
                serde_json::json!({ "LibraryId": id, "Value": value }),
                &format!("Blocked referrer {value} on video library {id}"),
            );
        }
        StreamLibraryReferrerAction::RemoveBlocked { id, value } => {
            let id = id.get();
            core.remove_video_library_blocked_referrer(*id, value)
                .await?;
            output::print_mutation_result(
                format,
                "remove-blocked",
                "stream-library-referrer",
                serde_json::json!({ "LibraryId": id, "Value": value }),
                &format!("Removed blocked referrer {value} from video library {id}"),
            );
        }
    }
    Ok(())
}

async fn handle_library_watermark(
    core: &CoreClient,
    action: &StreamLibraryWatermarkAction,
    format: OutputFormat,
    quiet: bool,
) -> Result<()> {
    match action {
        StreamLibraryWatermarkAction::Set { id, file } => {
            let id = id.get();
            // Stream the image from disk rather than buffering it in memory.
            let fh = tokio::fs::File::open(file)
                .await
                .with_context(|| format!("opening watermark file: {file}"))?;
            let file_size = fh
                .metadata()
                .await
                .with_context(|| format!("reading metadata for: {file}"))?
                .len();
            let pb = progress::file_progress(file_size, quiet);
            let body: reqwest::Body = if let Some(bar) = &pb {
                reqwest::Body::wrap_stream(ReaderStream::new(bar.wrap_async_read(fh)))
            } else {
                reqwest::Body::wrap_stream(ReaderStream::new(fh))
            };
            core.set_video_library_watermark(*id, body).await?;
            progress::finish_with_message(
                pb.as_ref(),
                format!("Set watermark for video library {id}"),
            );
            if pb.is_none() {
                output::print_mutation_result(
                    format,
                    "set",
                    "stream-library-watermark",
                    serde_json::json!({ "LibraryId": id }),
                    &format!("Set watermark for video library {id}"),
                );
            }
        }
        StreamLibraryWatermarkAction::Delete { id } => {
            let id = id.get();
            core.delete_video_library_watermark(*id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "stream-library-watermark",
                serde_json::json!({ "LibraryId": id }),
                &format!("Deleted watermark from video library {id}"),
            );
        }
    }
    Ok(())
}

async fn resolve_stream_client(
    library_id: i64,
    opts: &auth::ClientOpts<'_>,
) -> Result<StreamClient> {
    let key = match auth::get_stream_key() {
        Some(key) => key,
        None => {
            let account_key = auth::get_api_key()?;
            if is_scoped_api_key(&account_key) {
                // The Stream API takes scoped keys directly, and the library's
                // own key is hidden from a key with only `VideoLibrary.Read`.
                account_key
            } else {
                fetch_library_api_key(library_id, opts).await?
            }
        }
    };
    let mut client = StreamClient::new(key);
    if let Some(url) = auth::get_stream_url() {
        client = client.with_base_url(url);
    }
    client = client
        .with_debug(opts.debug)
        .with_debug_reveal_secrets(opts.reveal_secrets)
        .with_dry_run(opts.dry_run);
    if let Some(dir) = auth::get_record_dir(opts.record) {
        client = client.with_record(dir);
    }
    Ok(client)
}

/// Resolve the raw Stream API key for a library.
///
/// The TUS resumable-upload path needs the key itself (not a wrapped client)
/// to compute the presigned signature, and that signature is only valid for the
/// library's own key: prefer `BUNNY_STREAM_KEY`, else read the library's
/// `ApiKey`.
async fn resolve_stream_api_key(library_id: i64, opts: &auth::ClientOpts<'_>) -> Result<String> {
    match auth::get_stream_key() {
        Some(key) => Ok(key),
        None => fetch_library_api_key(library_id, opts).await,
    }
}

/// Read a library's `ApiKey` via the core API.
///
/// A GET, so it always runs, even under `--dry-run`: the key can still be
/// resolved before the first mutating request is blocked.
async fn fetch_library_api_key(library_id: i64, opts: &auth::ClientOpts<'_>) -> Result<String> {
    let lib = auth::core_client(opts)?
        .get_video_library(library_id)
        .await?;
    if lib.api_key.is_empty() {
        bail!(
            "could not determine the stream API key for library {library_id}: set \
             BUNNY_STREAM_KEY (a scoped BUNNY_API_KEY only sees it with the \
             VideoLibrary.Update permission)"
        );
    }
    Ok(lib.api_key)
}

#[allow(clippy::too_many_arguments)]
async fn handle_video(
    action: &StreamVideoAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    yes: bool,
    quiet: bool,
    record: Option<&str>,
    reveal: bool,
) -> Result<()> {
    let opts = auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: reveal,
    };
    match action {
        StreamVideoAction::List {
            library_id,
            page,
            items_per_page,
            search,
            collection,
            order_by,
            all,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            if *all {
                const AUTO_PER_PAGE: u32 = 1000;
                let mut current_page: u32 = 1;
                let mut accumulated: Vec<Video> = Vec::new();
                loop {
                    let result = stream
                        .list_videos(
                            *library_id,
                            Some(current_page),
                            Some(AUTO_PER_PAGE),
                            search.as_deref(),
                            collection.as_deref(),
                            order_by.as_deref(),
                        )
                        .await?;
                    let more = has_more_items(&result);
                    if let OutputFormat::Json = format {
                        accumulated.extend(result.items);
                    } else {
                        let rows: Vec<VideoRow> = result.items.iter().map(VideoRow::from).collect();
                        output::print_data(&rows, format);
                    }
                    if !more {
                        break;
                    }
                    current_page += 1;
                }
                if let OutputFormat::Json = format {
                    let total = accumulated.len() as i64;
                    let envelope = PaginatedListJson {
                        items: &accumulated,
                        current_page: current_page as i64,
                        total_items: total,
                        has_more_items: false,
                    };
                    let json = serde_json::to_string_pretty(&envelope)
                        .context("failed to serialize to JSON")?;
                    println!("{json}");
                }
            } else {
                let result = stream
                    .list_videos(
                        *library_id,
                        *page,
                        *items_per_page,
                        search.as_deref(),
                        collection.as_deref(),
                        order_by.as_deref(),
                    )
                    .await?;
                if let OutputFormat::Json = format {
                    let envelope = PaginatedListJson {
                        items: &result.items,
                        current_page: result.current_page,
                        total_items: result.total_items,
                        has_more_items: has_more_items(&result),
                    };
                    let json = serde_json::to_string_pretty(&envelope)
                        .context("failed to serialize to JSON")?;
                    println!("{json}");
                } else {
                    let rows: Vec<VideoRow> = result.items.iter().map(VideoRow::from).collect();
                    output::print_data(&rows, format);
                }
            }
        }
        StreamVideoAction::Get {
            library_id,
            video_id,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let video = stream.get_video(*library_id, video_id).await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&video).expect("failed to serialize to JSON");
                println!("{json}");
            } else {
                let row = VideoRow::from(&video);
                output::print_single(&row, format);
            }
        }
        StreamVideoAction::Upload {
            library_id,
            file,
            title,
            collection_id,
            jit_enabled,
            enabled_resolutions,
            enabled_output_codecs,
            transcribe_enabled,
            transcribe_languages,
            source_language,
            generate_title,
            generate_description,
            generate_chapters,
            generate_moments,
            resumable,
            chunk_size,
            state_dir,
        } => {
            let upload_options = VideoUploadOptions {
                jit_enabled: *jit_enabled,
                enabled_resolutions: enabled_resolutions.clone(),
                enabled_output_codecs: enabled_output_codecs.clone(),
                transcribe_enabled: *transcribe_enabled,
                transcribe_languages: transcribe_languages.clone(),
                source_language: source_language.clone(),
                generate_title: *generate_title,
                generate_description: *generate_description,
                generate_chapters: *generate_chapters,
                generate_moments: *generate_moments,
            };
            let stream = resolve_stream_client(*library_id, &opts).await?;
            // The resumable TUS path signs with the library's own API key.
            // Resolve it before creating the video, so that a key that cannot
            // read it fails without leaving an empty video behind.
            let tus_api_key = if *resumable {
                Some(resolve_stream_api_key(*library_id, &opts).await?)
            } else {
                None
            };
            let video_title = title.as_deref().unwrap_or_else(|| {
                std::path::Path::new(file)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(file.as_str())
            });

            // For resumable uploads, re-running the same command against the
            // same file must resume the video created by the previous run —
            // not create a brand-new video every time, which would silently
            // defeat resume (a fresh GUID never matches the persisted
            // session's GUID). Look up any still-valid session first.
            let resumed_video_id = if *resumable {
                stream_tus::find_resumable_session(*library_id, file, state_dir.as_deref())
            } else {
                None
            };

            let video = if let Some(existing_id) = &resumed_video_id {
                stream.get_video(*library_id, existing_id).await?
            } else {
                let mut create_body = CreateVideo::new(video_title);
                if let Some(cid) = collection_id {
                    create_body = create_body.collection_id(cid);
                }
                stream.create_video(*library_id, &create_body).await?
            };

            if let Some(api_key) = tus_api_key {
                let mut uploader = TusUploader::new(*library_id, api_key, &video.guid)
                    .with_debug(debug)
                    .with_dry_run(dry_run);
                if let Some(url) = auth::get_stream_url() {
                    uploader = uploader.with_base_url(url);
                }
                if let Some(cs) = chunk_size {
                    uploader = uploader.with_chunk_size(*cs);
                }
                let params = stream_tus::ResumableUpload {
                    uploader,
                    library_id: *library_id,
                    video_id: &video.guid,
                    title: video_title,
                    file,
                    options: &upload_options,
                    state_dir: state_dir.as_deref(),
                    quiet: quiet || dry_run,
                };
                stream_tus::run_resumable_upload(params).await?;
            } else {
                // Open the file and get its size for the progress bar.
                let fh = tokio::fs::File::open(file)
                    .await
                    .with_context(|| format!("opening file: {file}"))?;
                let file_size = fh
                    .metadata()
                    .await
                    .with_context(|| format!("reading metadata for: {file}"))?
                    .len();

                // No point animating a progress bar for an upload that will
                // be blocked before the first byte leaves the process.
                let pb = progress::file_progress(file_size, quiet || dry_run);

                let body: reqwest::Body = if let Some(bar) = &pb {
                    reqwest::Body::wrap_stream(ReaderStream::new(bar.wrap_async_read(fh)))
                } else {
                    reqwest::Body::wrap_stream(ReaderStream::new(fh))
                };

                stream
                    .upload_video(*library_id, &video.guid, body, &upload_options)
                    .await?;

                progress::finish_with_message(
                    pb.as_ref(),
                    format!("Uploaded {} ({})", video.guid, video.title),
                );
                if pb.is_none() && !quiet {
                    output::print_mutation_result(
                        format,
                        "upload",
                        "stream-video",
                        serde_json::json!({ "Guid": video.guid }),
                        &format!("Uploaded video {} ({})", video.guid, video.title),
                    );
                }
            }

            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&video).expect("failed to serialize to JSON");
                println!("{json}");
            } else {
                let row = VideoRow::from(&video);
                output::print_single(&row, format);
            }
        }
        StreamVideoAction::Update {
            library_id,
            video_id,
            title,
            collection_id,
            config_json,
        } => {
            let metadata = load_video_metadata_json(config_json.as_deref())?;
            if title.is_none() && collection_id.is_none() && metadata.is_none() {
                bail!(
                    "at least one update flag is required (--title, --collection-id, or --config-json)"
                );
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let mut body = UpdateVideo::new();
            if let Some(t) = title {
                body = body.title(t);
            }
            if let Some(cid) = collection_id {
                body = body.collection_id(cid);
            }
            if let Some(meta) = metadata {
                if let Some(chapters) = meta.chapters {
                    body = body.chapters(chapters);
                }
                if let Some(moments) = meta.moments {
                    body = body.moments(moments);
                }
                if let Some(meta_tags) = meta.meta_tags {
                    body = body.meta_tags(meta_tags);
                }
            }
            stream.update_video(*library_id, video_id, &body).await?;
            let video = stream.get_video(*library_id, video_id).await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&video).expect("failed to serialize to JSON");
                println!("{json}");
            } else {
                let row = VideoRow::from(&video);
                output::print_single(&row, format);
            }
        }
        StreamVideoAction::Fetch {
            library_id,
            url,
            title,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let mut body = FetchVideo::new(url);
            if let Some(t) = title {
                body = body.title(t);
            }
            let status = stream.fetch_video(*library_id, &body).await?;
            if status.success {
                // Redact query string from URL to avoid leaking signed tokens or credentials.
                let safe_url = url.split('?').next().unwrap_or(url);
                eprintln!("Fetch initiated from {safe_url}");
                eprintln!("The video will appear in the library once processing completes.");
                eprintln!("Check status with: hoppy stream video list --library-id {library_id}");
            } else {
                bail!(
                    "fetch failed: {}",
                    status.message.as_deref().unwrap_or("unknown error")
                );
            }
        }
        StreamVideoAction::Delete {
            library_id,
            video_id,
        } => {
            if !yes {
                eprint!("Delete video {video_id} from library {library_id}? [y/N] ");
                io::stderr().flush()?;
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line)?;
                let answer = line.trim().to_lowercase();
                if answer != "y" && answer != "yes" {
                    eprintln!("Aborted.");
                    return Ok(());
                }
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            stream.delete_video(*library_id, video_id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "stream-video",
                serde_json::json!({}),
                &format!("Deleted video {video_id} from library {library_id}"),
            );
        }
        StreamVideoAction::Caption { action } => {
            handle_caption(action, format, debug, dry_run, record, reveal).await?;
        }
        StreamVideoAction::Transcribe {
            library_id,
            video_id,
            force,
            language,
            target_languages,
            generate_title,
            generate_description,
            generate_chapters,
            generate_moments,
        } => {
            let mut any = false;
            let mut settings = TranscribeSettings::new();
            if let Some(lang) = language {
                settings = settings.source_language(lang);
                any = true;
            }
            if !target_languages.is_empty() {
                settings = settings.target_languages(target_languages.iter().map(|s| s.as_str()));
                any = true;
            }
            if *generate_title {
                settings = settings.generate_title(true);
                any = true;
            }
            if *generate_description {
                settings = settings.generate_description(true);
                any = true;
            }
            if *generate_chapters {
                settings = settings.generate_chapters(true);
                any = true;
            }
            if *generate_moments {
                settings = settings.generate_moments(true);
                any = true;
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let status = stream
                .transcribe_video(
                    *library_id,
                    video_id,
                    *force,
                    if any { Some(&settings) } else { None },
                )
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&status).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                eprintln!(
                    "Triggered transcription for {video_id}: {}",
                    status.message.as_deref().unwrap_or("queued")
                );
            }
        }
        StreamVideoAction::Heatmap {
            library_id,
            video_id,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let heatmap = stream.get_video_heatmap(*library_id, video_id).await?;
            if let OutputFormat::Json = format {
                let json = serde_json::to_string_pretty(&heatmap)
                    .context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                match &heatmap.heatmap {
                    None => eprintln!("No heatmap data"),
                    Some(map) if map.is_empty() => eprintln!("No heatmap data"),
                    Some(map) => {
                        let mut segments: Vec<_> = map.iter().collect();
                        segments.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
                        #[derive(serde::Serialize, tabled::Tabled)]
                        struct HeatmapRow {
                            #[tabled(rename = "Segment")]
                            segment: String,
                            #[tabled(rename = "Intensity")]
                            intensity: i32,
                        }
                        let rows: Vec<HeatmapRow> = segments
                            .into_iter()
                            .map(|(k, v)| HeatmapRow {
                                segment: k.clone(),
                                intensity: *v,
                            })
                            .collect();
                        output::print_data(&rows, format);
                    }
                }
            }
        }
        StreamVideoAction::Reencode {
            library_id,
            video_id,
            codec,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let video = if let Some(codec_str) = codec {
                let c = EncoderOutputCodec::parse(codec_str).ok_or_else(|| {
                    anyhow::anyhow!(
                        "invalid codec {:?}; expected one of: x264, vp9, hevc, av1",
                        codec_str
                    )
                })?;
                stream
                    .reencode_video_using_codec(*library_id, video_id, c)
                    .await?
            } else {
                stream.reencode_video(*library_id, video_id).await?
            };
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&video).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                let row = VideoRow::from(&video);
                output::print_single(&row, format);
            }
        }
        StreamVideoAction::Repackage {
            library_id,
            video_id,
            discard_originals,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let video = stream
                .repackage_video(*library_id, video_id, !discard_originals)
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&video).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                let row = VideoRow::from(&video);
                output::print_single(&row, format);
            }
        }
        StreamVideoAction::SmartGenerate {
            library_id,
            video_id,
            language,
            generate_title,
            generate_description,
            generate_chapters,
            generate_moments,
        } => {
            let mut settings = SmartGenerateSettings::new();
            if let Some(lang) = language {
                settings = settings.source_language(lang);
            }
            if *generate_title {
                settings = settings.generate_title(true);
            }
            if *generate_description {
                settings = settings.generate_description(true);
            }
            if *generate_chapters {
                settings = settings.generate_chapters(true);
            }
            if *generate_moments {
                settings = settings.generate_moments(true);
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let status = stream
                .smart_generate(*library_id, video_id, &settings)
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&status).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                eprintln!(
                    "Triggered smart-generate for {video_id}: {}",
                    status.message.as_deref().unwrap_or("queued")
                );
            }
        }
        StreamVideoAction::SetThumbnail {
            library_id,
            video_id,
            thumbnail_url,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let status = stream
                .set_video_thumbnail(*library_id, video_id, Some(thumbnail_url))
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&status).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                eprintln!(
                    "Set thumbnail for {video_id}: {}",
                    status.message.as_deref().unwrap_or("ok")
                );
            }
        }
        StreamVideoAction::Resolutions { action } => {
            handle_resolutions(action, format, debug, dry_run, yes, record, reveal).await?;
        }
        StreamVideoAction::Storage {
            library_id,
            video_id,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let envelope = stream.get_video_storage_size(*library_id, video_id).await?;
            if let OutputFormat::Json = format {
                let json = serde_json::to_string_pretty(&envelope)
                    .context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                #[derive(serde::Serialize, tabled::Tabled)]
                struct StorageRow {
                    #[tabled(rename = "Category")]
                    category: String,
                    #[tabled(rename = "Bytes")]
                    bytes: i64,
                }
                if let Some(data) = &envelope.data {
                    let mut rows = vec![
                        StorageRow {
                            category: "Originals".to_owned(),
                            bytes: data.originals,
                        },
                        StorageRow {
                            category: "Thumbnails".to_owned(),
                            bytes: data.thumbnails,
                        },
                        StorageRow {
                            category: "Previews".to_owned(),
                            bytes: data.previews,
                        },
                        StorageRow {
                            category: "MP4 Fallback".to_owned(),
                            bytes: data.mp4_fallback,
                        },
                        StorageRow {
                            category: "Miscellaneous".to_owned(),
                            bytes: data.miscellaneous,
                        },
                    ];
                    if let Some(encoded) = &data.encoded {
                        let mut renditions: Vec<_> = encoded.iter().collect();
                        renditions.sort_by_key(|(k, _)| k.as_str());
                        for (key, r) in renditions {
                            rows.push(StorageRow {
                                category: format!("Encoded/{key}"),
                                bytes: r.size,
                            });
                        }
                    }
                    output::print_data(&rows, format);
                } else {
                    eprintln!("No storage data available");
                }
            }
        }
        StreamVideoAction::Oembed {
            url,
            library_id,
            max_width,
            max_height,
            token,
            expires,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let oembed = stream
                .get_oembed(url, *max_width, *max_height, token.as_deref(), *expires)
                .await?;
            let json =
                serde_json::to_string_pretty(&oembed).context("failed to serialize to JSON")?;
            println!("{json}");
        }
        StreamVideoAction::PlayData {
            library_id,
            video_id,
            token,
            expires,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let data = stream
                .get_video_play_data(*library_id, video_id, token.as_deref(), *expires)
                .await?;
            let json =
                serde_json::to_string_pretty(&data).context("failed to serialize to JSON")?;
            println!("{json}");
        }
        StreamVideoAction::PlayHeatmap {
            library_id,
            video_id,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let heatmap = stream.get_video_play_heatmap(*library_id, video_id).await?;
            if let OutputFormat::Json = format {
                let json = serde_json::to_string_pretty(&heatmap)
                    .context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                match &heatmap.heatmap {
                    None => eprintln!("No heatmap data"),
                    Some(map) if map.is_empty() => eprintln!("No heatmap data"),
                    Some(map) => {
                        let mut segments: Vec<_> = map.iter().collect();
                        segments.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
                        #[derive(serde::Serialize, tabled::Tabled)]
                        struct HeatmapRow {
                            #[tabled(rename = "Segment")]
                            segment: String,
                            #[tabled(rename = "Intensity")]
                            intensity: i32,
                        }
                        let rows: Vec<HeatmapRow> = segments
                            .into_iter()
                            .map(|(k, v)| HeatmapRow {
                                segment: k.clone(),
                                intensity: *v,
                            })
                            .collect();
                        output::print_data(&rows, format);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Nested video-metadata arrays supplied via `--config-json <file>` for
/// `stream video update`. Any subset of the three keys may be present.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VideoMetadataJson {
    #[serde(default)]
    chapters: Option<Vec<Chapter>>,
    #[serde(default)]
    moments: Option<Vec<Moment>>,
    #[serde(default, alias = "metatags")]
    meta_tags: Option<Vec<MetaTag>>,
}

/// Read and parse a `--config-json` file for `stream video update`.
/// Returns `Ok(None)` when `path` is `None`.
fn load_video_metadata_json(path: Option<&std::path::Path>) -> Result<Option<VideoMetadataJson>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("reading --config-json file {}", path.display()))?;
    let meta: VideoMetadataJson = serde_json::from_str(&raw)
        .with_context(|| format!("parsing --config-json file {}", path.display()))?;
    Ok(Some(meta))
}

async fn handle_resolutions(
    action: &StreamResolutionsAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    yes: bool,
    record: Option<&str>,
    reveal: bool,
) -> Result<()> {
    let opts = auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: reveal,
    };
    match action {
        StreamResolutionsAction::List {
            library_id,
            video_id,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let envelope = stream.get_video_resolutions(*library_id, video_id).await?;
            if let OutputFormat::Json = format {
                let json = serde_json::to_string_pretty(&envelope)
                    .context("failed to serialize to JSON")?;
                println!("{json}");
            } else if let Some(data) = &envelope.data {
                #[derive(serde::Serialize, tabled::Tabled)]
                struct ResRow {
                    #[tabled(rename = "Type")]
                    res_type: String,
                    #[tabled(rename = "Resolutions")]
                    resolutions: String,
                }
                let rows = vec![
                    ResRow {
                        res_type: "Available".to_owned(),
                        resolutions: data.available_resolutions.join(", "),
                    },
                    ResRow {
                        res_type: "Configured".to_owned(),
                        resolutions: data.configured_resolutions.join(", "),
                    },
                    ResRow {
                        res_type: "Playlist".to_owned(),
                        resolutions: data
                            .playlist_resolutions
                            .iter()
                            .filter_map(|r| r.resolution.as_deref())
                            .collect::<Vec<_>>()
                            .join(", "),
                    },
                ];
                output::print_data(&rows, format);
            } else {
                eprintln!("No resolution data available");
            }
        }
        StreamResolutionsAction::Cleanup {
            library_id,
            video_id,
            resolutions,
            delete_non_configured,
            delete_original,
            delete_mp4_files,
        } => {
            if resolutions.is_none()
                && !*delete_non_configured
                && !*delete_original
                && !*delete_mp4_files
            {
                bail!(
                    "specify what to delete: --resolutions, --delete-non-configured, --delete-original, or --delete-mp4-files (combine with --dry-run to preview)"
                );
            }
            // The global `--dry-run` flag drives this endpoint's own
            // server-side `?dryRun=true` preview (see `StreamClient::
            // cleanup_video_resolutions`, which bypasses the client-level
            // dry-run block for exactly this call) — so skip the
            // confirmation prompt exactly as `--yes` would.
            if !dry_run && !yes {
                eprint!(
                    "Cleanup resolutions for video {video_id}? This permanently deletes files. [y/N] "
                );
                io::stderr().flush()?;
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line)?;
                let answer = line.trim().to_lowercase();
                if answer != "y" && answer != "yes" {
                    eprintln!("Aborted.");
                    return Ok(());
                }
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let cleanup_opts = StreamCleanupResolutions {
                resolutions_to_delete: resolutions.as_deref(),
                delete_non_configured_resolutions: *delete_non_configured,
                delete_original: *delete_original,
                delete_mp4_files: *delete_mp4_files,
                dry_run,
            };
            let status = stream
                .cleanup_video_resolutions(*library_id, video_id, &cleanup_opts)
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&status).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                let prefix = if dry_run { "[dry-run] " } else { "" };
                eprintln!(
                    "{prefix}Cleanup for {video_id}: {}",
                    status.message.as_deref().unwrap_or("done")
                );
                if let Some(plan) = &status.data {
                    print!("{}", render_cleanup_plan(plan, dry_run));
                }
            }
        }
    }
    Ok(())
}

fn join_or_dash(items: Option<&Vec<String>>) -> String {
    match items {
        Some(v) if !v.is_empty() => v.join(", "),
        _ => "-".to_owned(),
    }
}

/// Human-readable cleanup plan (the main `--dry-run` output).
fn render_cleanup_plan(plan: &ResolutionsCleanupModel, dry_run: bool) -> String {
    let mut out = String::new();
    let heading = if dry_run {
        "Plan (nothing changed)"
    } else {
        "Result"
    };
    out.push_str(&format!("{heading}:\n"));
    out.push_str(&format!(
        "  Resolutions to delete:    {}\n",
        join_or_dash(plan.resolutions_to_delete.as_ref())
    ));
    out.push_str(&format!(
        "    from HLS playlist:      {}\n",
        join_or_dash(plan.resolutions_to_delete_from_playlist.as_ref())
    ));
    out.push_str(&format!(
        "    from storage:           {}\n",
        join_or_dash(plan.resolutions_to_delete_from_storage.as_ref())
    ));
    out.push_str(&format!(
        "    from MP4 fallback:      {}\n",
        join_or_dash(plan.resolutions_to_delete_from_mp4.as_ref())
    ));
    out.push_str(&format!(
        "  Storage objects:          {}\n",
        join_or_dash(plan.storage_objects_to_delete.as_ref())
    ));
    out.push_str(&format!(
        "  Resolutions afterwards:   {}\n",
        join_or_dash(plan.available_resolutions_after.as_ref())
    ));
    if !dry_run {
        out.push_str(&format!(
            "  Updated available list:   {}\n  Rewrote HLS playlist:     {}\n  Deleted storage objects:  {}\n  Deleted original:         {}\n",
            plan.updated_available_resolutions,
            plan.modified_playlist,
            plan.deleted_storage_objects,
            plan.deleted_original
        ));
    }
    out
}

async fn handle_caption(
    action: &StreamCaptionAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    record: Option<&str>,
    reveal: bool,
) -> Result<()> {
    let opts = auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: reveal,
    };
    match action {
        StreamCaptionAction::Add {
            library_id,
            video_id,
            srclang,
            file,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let content = std::fs::read_to_string(file)
                .with_context(|| format!("failed to read caption file: {file}"))?;
            let result = stream
                .add_caption(*library_id, video_id, srclang, &content)
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&result).context("failed to serialize to JSON")?;
                println!("{json}");
            } else {
                output::print_mutation_result(
                    format,
                    "add",
                    "stream-caption",
                    serde_json::json!({}),
                    &format!("Added {srclang} captions to video {video_id}"),
                );
            }
        }
        StreamCaptionAction::Delete {
            library_id,
            video_id,
            srclang,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            stream
                .delete_caption(*library_id, video_id, srclang)
                .await?;
            output::print_mutation_result(
                format,
                "delete",
                "stream-caption",
                serde_json::json!({}),
                &format!("Deleted {srclang} captions from video {video_id}"),
            );
        }
    }
    Ok(())
}

async fn handle_collection(
    action: &StreamCollectionAction,
    format: OutputFormat,
    debug: bool,
    dry_run: bool,
    yes: bool,
    record: Option<&str>,
    reveal: bool,
) -> Result<()> {
    let opts = auth::ClientOpts {
        debug,
        dry_run,
        record,
        reveal_secrets: reveal,
    };
    match action {
        StreamCollectionAction::List {
            library_id,
            page,
            items_per_page,
            search,
            order_by,
            all,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            if *all {
                const AUTO_PER_PAGE: u32 = 1000;
                let mut current_page: u32 = 1;
                let mut accumulated: Vec<Collection> = Vec::new();
                loop {
                    let result = stream
                        .list_collections(
                            *library_id,
                            Some(current_page),
                            Some(AUTO_PER_PAGE),
                            search.as_deref(),
                            order_by.as_deref(),
                        )
                        .await?;
                    let more = has_more_items(&result);
                    if let OutputFormat::Json = format {
                        accumulated.extend(result.items);
                    } else {
                        let rows: Vec<CollectionRow> =
                            result.items.iter().map(CollectionRow::from).collect();
                        output::print_data(&rows, format);
                    }
                    if !more {
                        break;
                    }
                    current_page += 1;
                }
                if let OutputFormat::Json = format {
                    let total = accumulated.len() as i64;
                    let envelope = PaginatedListJson {
                        items: &accumulated,
                        current_page: current_page as i64,
                        total_items: total,
                        has_more_items: false,
                    };
                    let json = serde_json::to_string_pretty(&envelope)
                        .context("failed to serialize to JSON")?;
                    println!("{json}");
                }
            } else {
                let result = stream
                    .list_collections(
                        *library_id,
                        *page,
                        *items_per_page,
                        search.as_deref(),
                        order_by.as_deref(),
                    )
                    .await?;
                if let OutputFormat::Json = format {
                    let envelope = PaginatedListJson {
                        items: &result.items,
                        current_page: result.current_page,
                        total_items: result.total_items,
                        has_more_items: has_more_items(&result),
                    };
                    let json = serde_json::to_string_pretty(&envelope)
                        .context("failed to serialize to JSON")?;
                    println!("{json}");
                } else {
                    let rows: Vec<CollectionRow> =
                        result.items.iter().map(CollectionRow::from).collect();
                    output::print_data(&rows, format);
                }
            }
        }
        StreamCollectionAction::Get {
            library_id,
            collection_id,
        } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let collection = stream.get_collection(*library_id, collection_id).await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&collection).expect("failed to serialize to JSON");
                println!("{json}");
            } else {
                let row = CollectionRow::from(&collection);
                output::print_single(&row, format);
            }
        }
        StreamCollectionAction::Create { library_id, name } => {
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let body = CreateCollection::new(name);
            let collection = stream.create_collection(*library_id, &body).await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&collection).expect("failed to serialize to JSON");
                println!("{json}");
            } else {
                let row = CollectionRow::from(&collection);
                output::print_single(&row, format);
            }
        }
        StreamCollectionAction::Update {
            library_id,
            collection_id,
            name,
        } => {
            if name.is_none() {
                bail!("at least one update flag is required (--name)");
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            let mut body = UpdateCollection::new();
            if let Some(n) = name {
                body = body.name(n);
            }
            let collection = stream
                .update_collection(*library_id, collection_id, &body)
                .await?;
            if let OutputFormat::Json = format {
                let json =
                    serde_json::to_string_pretty(&collection).expect("failed to serialize to JSON");
                println!("{json}");
            } else {
                let row = CollectionRow::from(&collection);
                output::print_single(&row, format);
            }
        }
        StreamCollectionAction::Delete {
            library_id,
            collection_id,
        } => {
            if !yes {
                eprint!("Delete collection {collection_id} from library {library_id}? [y/N] ");
                io::stderr().flush()?;
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line)?;
                let answer = line.trim().to_lowercase();
                if answer != "y" && answer != "yes" {
                    eprintln!("Aborted.");
                    return Ok(());
                }
            }
            let stream = resolve_stream_client(*library_id, &opts).await?;
            stream.delete_collection(*library_id, collection_id).await?;
            output::print_mutation_result(
                format,
                "delete",
                "stream-collection",
                serde_json::json!({}),
                &format!("Deleted collection {collection_id} from library {library_id}"),
            );
        }
    }
    Ok(())
}

/// Whether a `PaginatedList` has more pages after the current one.
fn has_more_items<T>(list: &bunny_net_api::stream::PaginatedList<T>) -> bool {
    list.current_page.saturating_mul(list.items_per_page as i64) < list.total_items
}

/// Render a single video library.
///
/// `ApiKey` and `ReadOnlyApiKey` are sensitive — they grant full
/// (resp. read-only) access to the library. They are redacted by default
/// across every output format; `--reveal` opts in to the raw values.
fn print_library(lib: &VideoLibrary, format: OutputFormat, redact_cfg: &RedactConfig) {
    if let OutputFormat::Json = format {
        let mut value =
            serde_json::to_value(lib).expect("failed to serialize video library to JSON");
        redact_secrets_in_json(&mut value, redact_cfg);
        let json = serde_json::to_string_pretty(&value).expect("failed to serialize to JSON");
        println!("{json}");
    } else {
        let detail = VideoLibraryDetail::from_library(lib, redact_cfg);
        output::print_single(&detail, format);
    }
}

/// Confirm, rotate a video-library API key, then re-fetch and display the library.
///
/// The reset endpoints return `204 No Content` — the new key is never echoed by
/// the API, so we re-fetch the library to surface it. The key is redacted unless
/// the user passed the global `--reveal` flag.
async fn reset_library_key(
    core: &CoreClient,
    format: OutputFormat,
    yes: bool,
    redact_cfg: &RedactConfig,
    id: i64,
    read_only: bool,
) -> Result<()> {
    let label = if read_only {
        "read-only API key"
    } else {
        "API key"
    };
    if !yes {
        eprint!(
            "Rotate the {label} for video library {id}? This invalidates the current key. [y/N] "
        );
        io::stderr().flush()?;
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        let answer = line.trim().to_lowercase();
        if answer != "y" && answer != "yes" {
            eprintln!("Aborted.");
            return Ok(());
        }
    }
    if read_only {
        core.reset_video_library_read_only_api_key(id).await?;
    } else {
        core.reset_video_library_api_key(id).await?;
    }
    // Re-fetch so the freshly-generated key can be shown.
    let lib = core.get_video_library(id).await.with_context(|| {
        format!(
            "{label} for video library {id} was rotated but the credential re-fetch failed — \
             run `{}` to retrieve it",
            crate::hint_cmds::stream_library_get(id)
        )
    })?;
    if !matches!(format, OutputFormat::Json) {
        eprintln!("Rotated {label} for video library {id}.");
    }
    print_library(&lib, format, redact_cfg);
    Ok(())
}
