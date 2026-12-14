use super::{
    models::*,
    store::{find, now, validate, LocalLibraryStore},
};
use crate::{
    error::{AppError, ErrorCode},
    netease::{
        client::{NeteaseClient, PagedResult},
        models::{AlbumSummary, PlaylistDetail},
    },
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, time::Duration};
use tokio::time::sleep;

fn difference<T: Clone>(left: &[T], right: &[T], key: impl Fn(&T) -> u64) -> Vec<T> {
    let mut seen: HashSet<_> = right.iter().map(&key).collect();
    left.iter()
        .filter(|x| seen.insert(key(x)))
        .cloned()
        .collect()
}
fn compute_track_diff(local: &[u64], cloud: &[u64], remove: bool) -> (Vec<u64>, Vec<u64>) {
    (
        difference(local, cloud, |id| *id),
        if remove {
            difference(cloud, local, |id| *id)
        } else {
            vec![]
        },
    )
}
fn compute_album_diff(
    local: &[AlbumSummary],
    cloud: &[AlbumSummary],
    remove: bool,
) -> (Vec<AlbumSummary>, Vec<AlbumSummary>) {
    (
        difference(local, cloud, |a| a.id),
        if remove {
            difference(cloud, local, |a| a.id)
        } else {
            vec![]
        },
    )
}

fn selected(s: &mut LocalLibrarySnapshot, opts: &SyncOptions) -> Result<(), AppError> {
    if let Some(ids) = &opts.playlist_ids {
        let selected: HashSet<_> = ids.iter().collect();
        s.playlists.retain(|p| selected.contains(&p.id));
        if selected.len() != s.playlists.len() {
            return Err(AppError::invalid_input("找不到选中的本地歌单"));
        }
    }
    Ok(())
}

fn check_owners(s: &LocalLibrarySnapshot, uid: u64, sync_albums: bool) -> Result<(), AppError> {
    for p in &s.playlists {
        if p.cloud_playlist_id.is_some() && p.cloud_owner_uid.is_some_and(|owner| owner != uid) {
            return Err(AppError::invalid_input(format!(
                "歌单「{}」属于其他网易云账号，请切换账号或取消选择",
                p.name
            )));
        }
    }
    if sync_albums && s.album_sync_owner_uid.is_some_and(|owner| owner != uid) {
        return Err(AppError::invalid_input(
            "专辑书架属于其他网易云账号，请切换账号或关闭专辑同步",
        ));
    }
    Ok(())
}

async fn detail(client: &NeteaseClient, pid: u64, uid: u64) -> Result<PlaylistDetail, AppError> {
    validate_detail(client.get_playlist_detail(pid).await?, pid, uid)
}

fn validate_detail(d: PlaylistDetail, pid: u64, uid: u64) -> Result<PlaylistDetail, AppError> {
    if d.partial || d.id != pid || d.track_count != d.tracks.len() as u64 {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            "云端歌单详情不完整，已跳过",
        ));
    }
    if d.creator_id != 0 && d.creator_id != uid {
        return Err(AppError::invalid_input(
            "云端歌单属于其他网易云账号，已阻止覆盖",
        ));
    }
    Ok(d)
}
struct Plan {
    add: Vec<u64>,
    remove: Vec<u64>,
    meta: bool,
    has_unpushed_cloud_extras: bool,
}
async fn plan(
    client: &NeteaseClient,
    p: &LocalPlaylist,
    uid: u64,
    remove: bool,
) -> Result<Plan, AppError> {
    validate(&p.name, &p.description)?;
    let local: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
    let Some(pid) = p.cloud_playlist_id else {
        return Ok(Plan {
            add: local,
            remove: vec![],
            meta: !p.description.is_empty(),
            has_unpushed_cloud_extras: false,
        });
    };
    let d = detail(client, pid, uid).await?;
    let cloud: Vec<_> = d.tracks.iter().map(|t| t.id).collect();
    let (add, to_remove) = compute_track_diff(&local, &cloud, remove);
    let has_unpushed_cloud_extras = !remove && !difference(&cloud, &local, |id| *id).is_empty();
    Ok(Plan {
        add,
        remove: to_remove,
        meta: p.name != d.name || p.description != d.description,
        has_unpushed_cloud_extras,
    })
}
fn complete_albums(page: PagedResult<AlbumSummary>) -> Result<Vec<AlbumSummary>, AppError> {
    if !page.complete {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            "云端专辑分页不完整，已停止专辑同步，请稍后重试",
        ));
    }
    Ok(page.items)
}

struct SyncPlan {
    playlists: Vec<(LocalPlaylist, Plan)>,
    subscribe: Vec<AlbumSummary>,
    unsubscribe: Vec<AlbumSummary>,
}

impl SyncPlan {
    fn hash(&self, uid: u64, options: &SyncOptions) -> Result<String, AppError> {
        // 固定字段顺序，按本地 ID 规范化歌单，保留实际的曲目和专辑操作顺序。
        let mut lists: Vec<_> = self
            .playlists
            .iter()
            .map(|(p, d)| {
                (
                    &p.id,
                    p.cloud_playlist_id,
                    &p.name,
                    &p.description,
                    &d.add,
                    &d.remove,
                    d.meta,
                    d.has_unpushed_cloud_extras,
                )
            })
            .collect();
        lists.sort_by_key(|item| item.0);
        let ids = |items: &[AlbumSummary]| items.iter().map(|a| a.id).collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&(
            uid,
            options.remove_cloud_extras,
            options.sync_albums,
            lists,
            ids(&self.subscribe),
            ids(&self.unsubscribe),
        ))
        .map_err(|e| AppError::internal("计算同步计划摘要", e))?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    fn verified(self, uid: u64, options: &SyncOptions) -> Result<Self, AppError> {
        let actual = self.hash(uid, options)?;
        if (options.remove_cloud_extras || options.expected_plan_hash.is_some())
            && options.expected_plan_hash.as_deref() != Some(actual.as_str())
        {
            return Err(AppError::invalid_input(
                "同步计划未确认或曲库在预览后已发生变化，请重新预览确认后再推送",
            ));
        }
        Ok(self)
    }
}

async fn prepare(
    netease: &NeteaseClient,
    store: &LocalLibraryStore,
    uid: u64,
    options: &SyncOptions,
) -> Result<(NeteaseClient, SyncPlan), AppError> {
    store.check_push(options)?;
    let mut s = store.snapshot()?;
    selected(&mut s, options)?;
    check_owners(&s, uid, options.sync_albums)?;
    let client = netease.library_session(uid).await?;
    let mut playlists = Vec::new();
    for p in s.playlists {
        let diff = plan(&client, &p, uid, options.remove_cloud_extras).await?;
        playlists.push((p, diff));
    }
    let (subscribe, unsubscribe) = if options.sync_albums {
        let local: Vec<_> = s.albums.into_iter().map(|a| a.album).collect();
        let cloud = complete_albums(client.get_subscribed_albums_paged().await?)?;
        compute_album_diff(&local, &cloud, options.remove_cloud_extras)
    } else {
        (vec![], vec![])
    };
    Ok((
        client,
        SyncPlan {
            playlists,
            subscribe,
            unsubscribe,
        },
    ))
}

pub async fn preview_sync(
    netease: &NeteaseClient,
    store: &LocalLibraryStore,
    uid: u64,
    options: SyncOptions,
) -> Result<SyncPreview, AppError> {
    let (_, plan) = prepare(netease, store, uid, &options).await?;
    Ok(SyncPreview {
        plan_hash: plan.hash(uid, &options)?,
        playlists: plan
            .playlists
            .into_iter()
            .map(|(p, diff)| SyncPlaylistDiff {
                local_id: p.id,
                name: p.name,
                cloud_playlist_id: p.cloud_playlist_id,
                will_create: p.cloud_playlist_id.is_none(),
                tracks_to_add: diff.add.len(),
                tracks_to_remove: diff.remove.len(),
                meta_changed: diff.meta,
            })
            .collect(),
        albums_to_subscribe: plan.subscribe,
        albums_to_unsubscribe: plan.unsubscribe,
    })
}
fn failure(kind: &str, id: impl ToString, name: &str, e: impl Into<AppError>) -> SyncItemError {
    SyncItemError {
        kind: kind.into(),
        target_id: id.to_string(),
        name: name.into(),
        message: e.into().message,
    }
}

async fn push_playlist(
    client: &NeteaseClient,
    store: &LocalLibraryStore,
    p: &LocalPlaylist,
    uid: u64,
    diff: &Plan,
    report: &mut SyncReport,
) -> Result<(), AppError> {
    let pid = if let Some(pid) = p.cloud_playlist_id {
        pid
    } else {
        let pid = client.create_playlist(&p.name, 0).await?.id;
        report.created_playlists += 1;
        let id = p.id.clone();
        store
            .commit(move |s| {
                let pl = find(s, &id)?;
                pl.cloud_playlist_id = Some(pid);
                pl.cloud_owner_uid = Some(uid);
                Ok(())
            })
            .await
            .map_err(|mut e| {
                e.message = format!("云端歌单 {pid} 已创建，但绑定失败，请先导入核对");
                e
            })?;
        pid
    };
    let changed = diff.meta || !diff.add.is_empty() || !diff.remove.is_empty();
    for (op, ids) in [("add", &diff.add), ("del", &diff.remove)] {
        for batch in ids.chunks(80) {
            if report.added_tracks + report.removed_tracks > 0 {
                sleep(Duration::from_millis(220)).await
            }
            client.manipulate_playlist_tracks(pid, op, batch).await?;
            if op == "add" {
                report.added_tracks += batch.len()
            } else {
                report.removed_tracks += batch.len()
            }
        }
    }
    if diff.meta {
        client
            .update_playlist_meta(pid, &p.name, &p.description)
            .await?
    }
    let id = p.id.clone();
    let keep_dirty = diff.has_unpushed_cloud_extras;
    store
        .commit(move |s| {
            let pl = find(s, &id)?;
            pl.cloud_owner_uid = Some(uid);
            pl.dirty = keep_dirty;
            pl.last_synced_at = Some(now());
            Ok(())
        })
        .await?;
    if p.cloud_playlist_id.is_some() && changed {
        report.updated_playlists += 1
    }
    Ok(())
}

pub async fn execute_sync(
    netease: &NeteaseClient,
    store: &LocalLibraryStore,
    uid: u64,
    options: SyncOptions,
) -> Result<SyncReport, AppError> {
    let _exclusive = store.exclusive()?;
    let (client, plan) = prepare(netease, store, uid, &options).await?;
    let plan = plan.verified(uid, &options)?;
    let mut report = SyncReport::default();
    for (p, diff) in &plan.playlists {
        if let Err(e) = push_playlist(&client, store, p, uid, diff, &mut report).await {
            report.errors.push(failure("playlist", &p.id, &p.name, e))
        }
    }
    let mut synced = None;
    if options.sync_albums {
        let mut failed = HashSet::new();
        let actions = plan
            .subscribe
            .into_iter()
            .map(|a| (a, true))
            .chain(plan.unsubscribe.into_iter().map(|a| (a, false)));
        for (index, (a, subscribe)) in actions.enumerate() {
            if index > 0 {
                sleep(Duration::from_millis(150)).await
            }
            match client.subscribe_album(a.id, subscribe).await {
                Ok(()) if subscribe => report.subscribed_albums += 1,
                Ok(()) => report.unsubscribed_albums += 1,
                Err(e) => {
                    failed.insert(a.id);
                    report.errors.push(failure("album", a.id, &a.name, e))
                }
            }
        }
        synced = Some(failed);
    }
    let success = report.errors.is_empty();
    report.snapshot = store
        .commit(move |s| {
            if let Some(failed) = synced {
                if failed.is_empty() {
                    s.album_sync_owner_uid = Some(uid);
                }
                for a in &mut s.albums {
                    a.synced_to_cloud = !failed.contains(&a.album.id)
                }
            }
            if success {
                s.last_sync_at = Some(now())
            }
            Ok(s.clone())
        })
        .await?;
    Ok(report)
}

fn should_import(
    s: &LocalLibrarySnapshot,
    pid: u64,
    liked: bool,
    creator_id: u64,
    uid: u64,
) -> bool {
    !liked
        && creator_id == uid
        && !s
            .playlists
            .iter()
            .any(|p| p.cloud_playlist_id == Some(pid) && p.dirty)
}

fn merge_playlist(
    s: &mut LocalLibrarySnapshot,
    d: PlaylistDetail,
    uid: u64,
) -> Result<bool, AppError> {
    validate(&d.name, &d.description)?;
    let time = now();
    let existing = s
        .playlists
        .iter_mut()
        .find(|p| p.cloud_playlist_id == Some(d.id));
    let updated = existing.is_some();
    let mut p = LocalPlaylist::new(d.name.trim().into(), d.description.trim().into(), time);
    p.tracks = d.tracks;
    p.cover_url = d.cover_url;
    p.cloud_playlist_id = Some(d.id);
    p.cloud_owner_uid = Some(uid);
    p.last_synced_at = Some(time);
    p.dirty = false;
    if let Some(old) = existing {
        p.id = old.id.clone();
        p.created_at = old.created_at;
        *old = p;
    } else {
        s.playlists.push(p)
    }
    Ok(updated)
}

fn import_albums(
    s: &mut LocalLibrarySnapshot,
    uid: u64,
    page: PagedResult<AlbumSummary>,
) -> Result<usize, AppError> {
    let albums = complete_albums(page)?;
    let mut count = 0;
    let cloud_ids: HashSet<u64> = albums.iter().map(|a| a.id).collect();
    for local in &mut s.albums {
        local.synced_to_cloud = cloud_ids.contains(&local.album.id);
    }
    for album in albums {
        if !s.albums.iter().any(|a| a.album.id == album.id) {
            s.albums.push(LocalAlbum {
                album,
                added_at: now(),
                synced_to_cloud: true,
            });
            count += 1
        }
    }
    s.album_recovery_pending = false;
    s.album_sync_owner_uid = Some(uid);
    Ok(count)
}

pub async fn import_from_cloud(
    netease: &NeteaseClient,
    store: &LocalLibraryStore,
    uid: u64,
) -> Result<CloudImportReport, AppError> {
    let _exclusive = store.exclusive()?;
    let client = netease.library_session(uid).await?;
    let mut s = store.snapshot()?;
    let mut report = CloudImportReport::default();
    let playlists = client.get_user_playlists_paged(uid).await?;
    if !playlists.complete {
        report.errors.push(failure(
            "playlist",
            uid,
            "歌单列表",
            AppError::new(
                ErrorCode::UpstreamApi,
                "云端歌单分页不完整，仅导入已获取的歌单",
            ),
        ));
    }
    for pl in playlists.items {
        if !should_import(&s, pl.id, pl.is_liked_playlist, pl.creator_id, uid) {
            continue;
        }
        match detail(&client, pl.id, uid)
            .await
            .and_then(|d| merge_playlist(&mut s, d, uid))
        {
            Ok(true) => report.updated_playlists += 1,
            Ok(false) => report.imported_playlists += 1,
            Err(e) => report.errors.push(failure("playlist", pl.id, &pl.name, e)),
        }
    }
    let albums = client
        .get_subscribed_albums_paged()
        .await
        .map_err(AppError::from)
        .and_then(|page| import_albums(&mut s, uid, page));
    match albums {
        Ok(count) => report.imported_albums = count,
        Err(e) => report.errors.push(failure("album", uid, "专辑书架", e)),
    }
    report.snapshot = store
        .commit(move |next| {
            *next = s;
            Ok(next.clone())
        })
        .await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_preserves_identity_and_skips_dirty_or_liked() {
        let mut s = LocalLibrarySnapshot::default();
        let mut d = PlaylistDetail {
            id: 10,
            name: "cloud".into(),
            description: String::new(),
            cover_url: String::new(),
            creator_id: 1,
            creator_name: String::new(),
            track_count: 0,
            subscribed: false,
            tracks: vec![],
            partial: false,
        };
        assert!(validate_detail(d.clone(), 10, 2).is_err());
        assert!(validate_detail(d.clone(), 10, 1).is_ok());
        assert!(!should_import(&s, d.id, true, 1, 1));
        assert!(!should_import(&s, d.id, false, 999, 1));
        assert!(!merge_playlist(&mut s, d.clone(), 1).unwrap());
        assert!(should_import(&s, d.id, false, 1, 1));
        let id = s.playlists[0].id.clone();
        d.name = "updated".into();
        assert!(merge_playlist(&mut s, d, 1).unwrap());
        assert_eq!(s.playlists.len(), 1);
        assert_eq!(s.playlists[0].id, id);
        assert_eq!(s.playlists[0].name, "updated");
        assert_eq!(s.playlists[0].cloud_owner_uid, Some(1));
        s.playlists[0].dirty = true;
        assert!(!should_import(&s, 10, false, 1, 1));
        assert!(should_import(&s, 11, false, 1, 1));
    }
    #[test]
    fn stable_track_diff() {
        assert_eq!(compute_track_diff(&[], &[], true), (vec![], vec![]));
        assert_eq!(
            compute_track_diff(&[3, 1, 3, 2], &[5, 1, 4, 5], true),
            (vec![3, 2], vec![5, 4])
        );
        assert_eq!(
            compute_track_diff(&[3, 1, 3, 2], &[5, 1, 4, 5], false),
            (vec![3, 2], vec![])
        );
        assert_eq!(compute_track_diff(&[2, 1], &[1, 2], true), (vec![], vec![]));
    }
    fn album(id: u64) -> AlbumSummary {
        AlbumSummary {
            id,
            name: id.to_string(),
            cover_url: String::new(),
            artist_name: String::new(),
            publish_time: 0,
            size: 0,
        }
    }
    #[test]
    fn album_diff_uses_ids() {
        let local = [album(2), album(2), album(1)];
        let cloud = [
            AlbumSummary {
                name: "changed".into(),
                ..album(1)
            },
            album(4),
            album(4),
        ];
        for remove in [true, false] {
            let (add, del) = compute_album_diff(&local, &cloud, remove);
            assert_eq!(add.len(), 1);
            assert_eq!(add[0].id, 2);
            assert_eq!(del.len(), usize::from(remove));
            if remove {
                assert_eq!(del[0].id, 4)
            }
        }
    }
    #[test]
    fn mirror_rejects_changed_tracks_or_albums_before_deletion() {
        let mut options: SyncOptions =
            serde_json::from_str(r#"{"removeCloudExtras":true}"#).unwrap();
        let mut p = LocalPlaylist::new("test".into(), String::new(), 1);
        p.cloud_playlist_id = Some(10);
        let make_plan = |tracks: &[u64], albums: &[AlbumSummary]| {
            let (add, remove) = compute_track_diff(&[1], tracks, true);
            let (subscribe, unsubscribe) = compute_album_diff(&[], albums, true);
            SyncPlan {
                playlists: vec![(
                    p.clone(),
                    Plan {
                        add,
                        remove,
                        meta: false,
                        has_unpushed_cloud_extras: false,
                    },
                )],
                subscribe,
                unsubscribe,
            }
        };
        let preview = make_plan(&[1, 2], &[album(3)]);
        let hash = preview.hash(1, &options).unwrap();
        assert!(preview.verified(1, &options).is_err());
        options.expected_plan_hash = Some(hash);
        let mut deleted = vec![];
        let mut push = |plan: SyncPlan| {
            plan.verified(1, &options).map(|verified| {
                deleted.extend_from_slice(&verified.playlists[0].1.remove);
                deleted.extend(verified.unsubscribe.iter().map(|a| a.id));
            })
        };
        assert!(push(make_plan(&[1, 2, 4], &[album(3)])).is_err());
        assert!(push(make_plan(&[1, 2], &[album(3), album(4)])).is_err());
        assert!(push(make_plan(&[1, 4], &[album(3)])).is_err());
        push(make_plan(&[1, 2], &[album(3)])).unwrap();
        assert_eq!(deleted, [2, 3]);
        options.remove_cloud_extras = false;
        assert!(make_plan(&[], &[]).verified(1, &options).is_err());
        options.expected_plan_hash = None;
        assert!(make_plan(&[], &[]).verified(1, &options).is_ok());
    }

    #[test]
    fn owner_guards_apply_only_to_selected_bound_items() {
        let mut s = LocalLibrarySnapshot::default();
        let mut p = LocalPlaylist::new("test".into(), String::new(), 1);
        p.cloud_playlist_id = Some(10);
        p.cloud_owner_uid = Some(1);
        s.playlists.push(p);
        assert!(check_owners(&s, 2, false).is_err());
        assert!(check_owners(&s, 1, true).is_ok());
        s.playlists.clear();
        s.album_sync_owner_uid = Some(1);
        assert!(check_owners(&s, 2, true).is_err());
        assert!(check_owners(&s, 2, false).is_ok());
    }

    #[test]
    fn partial_albums_block_sync_and_cannot_finish_recovery() {
        let mut s = LocalLibrarySnapshot {
            album_recovery_pending: true,
            ..Default::default()
        };
        let page = |complete| PagedResult {
            items: vec![album(1)],
            complete,
        };
        assert!(complete_albums(page(false)).is_err());
        assert!(import_albums(&mut s, 1, page(false)).is_err());
        assert!(
            s.album_recovery_pending && s.albums.is_empty() && s.album_sync_owner_uid.is_none()
        );
        assert_eq!(import_albums(&mut s, 1, page(true)).unwrap(), 1);
        assert!(!s.album_recovery_pending);
        assert_eq!(s.album_sync_owner_uid, Some(1));
    }

    #[test]
    fn legacy_snapshot_and_sync_ipc_fields() {
        let snapshot: LocalLibrarySnapshot = serde_json::from_value(serde_json::json!({
            "playlists":[{"id":"p","name":"old","description":"","coverUrl":"","tracks":[],
                "createdAt":1,"updatedAt":1,"cloudPlaylistId":10,"dirty":false}],
            "albums":[]
        }))
        .unwrap();
        assert_eq!(snapshot.playlists[0].cloud_owner_uid, None);
        assert_eq!(snapshot.album_sync_owner_uid, None);
        let encoded = serde_json::to_value(snapshot).unwrap();
        assert_eq!(
            encoded.get("albumSyncOwnerUid"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            encoded["playlists"][0].get("cloudOwnerUid"),
            Some(&serde_json::Value::Null)
        );
        let preview = SyncPreview {
            plan_hash: "digest".into(),
            ..Default::default()
        };
        let response = serde_json::to_value(preview).unwrap();
        let options: SyncOptions =
            serde_json::from_value(serde_json::json!({"expectedPlanHash":response["planHash"]}))
                .unwrap();
        assert_eq!(options.expected_plan_hash.as_deref(), Some("digest"));
    }

    #[test]
    fn options_and_selection() {
        let mut opts: SyncOptions = serde_json::from_str("{}").unwrap();
        assert!(opts.sync_albums && !opts.remove_cloud_extras && opts.playlist_ids.is_none());
        let mut s = LocalLibrarySnapshot::default();
        s.playlists
            .push(LocalPlaylist::new("name".into(), String::new(), 1));
        selected(&mut s, &opts).unwrap();
        assert_eq!(s.playlists.len(), 1);
        opts.playlist_ids = Some(vec!["missing".into()]);
        assert!(selected(&mut s, &opts).is_err());
        assert_eq!(
            serde_json::to_value(opts).unwrap()["playlistIds"][0],
            "missing"
        );
    }
}
