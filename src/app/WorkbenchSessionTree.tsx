/**
 * Sidebar session tree: pinned chats, then every chat under Chats, and the
 * multi-select bar. The chat section is for conversations only: project work
 * lives in the Coding Agent, so there is no project tree here.
 * Catalog paint lives here. Open/new-chat and UserMenu stay with the host.
 */
import type { Dispatch, MouseEvent, SetStateAction } from "react";
import { useMemo, useState } from "react";
import { SidebarProjectsMoreMenu } from "@/components/SidebarProjectsMoreMenu";
import { OverlayScroll } from "@/components/OverlayScroll";
import { VirtualList } from "@/components/VirtualList";
import { SidebarTreeReveal } from "@/components/SidebarTreeReveal";
import {
  SidebarSessionRow,
  type SidebarSessionRowLabels,
  type SidebarSessionWorktreeBadgeProp,
} from "@/components/SidebarSessionRow";
import { Tip } from "@/components/ui/tooltip";
import {
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconHome,
  IconListCheck,
  IconPin,
} from "@/components/icons";
import { createT } from "@/i18n";
import type { Locale } from "@/i18n";
import type { Project, SessionRow } from "@/lib/app/sidebarModels";
import type { ContextMenuState } from "@/lib/app/appDialogTypes";
import { areAllIdsSelected } from "@/lib/sessionSelect";
import {
  groupPinnedByWorkspaceRun,
  partitionGlobalPinned,
  sortSessionsForSidebar,
} from "@/lib/sidebarDateGroups";
import {
  bumpSidebarPage,
  clearSidebarPage,
  sidebarVisibleCount,
  type SidebarPageMap,
} from "@/lib/sidebarPagination";
import { notePreview } from "@/lib/sessionNotes";
import { SESSION_DROP_ORPHAN } from "@/lib/sessionMoveProject";
import type { SidebarProjectReorderApi } from "@/hooks/useSidebarProjectReorder";
import type { ProjectSpacesState } from "@/lib/projectSpaces";
import { SshRemoteSessionRail } from "@/components/SshRemoteSessionRail";

type TFn = ReturnType<typeof createT>;

/** Chats has no project groups: pinned chats form one group. */
const NO_PROJECTS: ReadonlySet<string> = new Set();

export type WorkbenchSessionTreeProps = {
  tr: TFn;
  locale: Locale;
  projects: Project[];
  visibleProjects: Project[];
  sessions: SessionRow[];
  projectsOpen: boolean;
  setProjectsOpen: Dispatch<SetStateAction<boolean>>;
  historyOpen: boolean;
  setHistoryOpen: Dispatch<SetStateAction<boolean>>;
  expandedProjects: Record<string, boolean>;
  setExpandedProjects: Dispatch<SetStateAction<Record<string, boolean>>>;
  projectSpaces: {
    state: ProjectSpacesState;
    switchTo: (id: string) => void;
  };
  promptCreateSpace: () => void;
  promptRenameSpace: (id: string) => void;
  confirmDeleteSpace: (id: string) => void;
  sessionSelectMode: boolean;
  selectedSessionIds: ReadonlySet<string>;
  selectableSessionCount: number;
  enterSessionSelectMode: (preselectId?: string) => void;
  exitSessionSelectMode: () => void;
  toggleSessionSelected: (id: string, opts?: { shiftKey?: boolean }) => void;
  toggleSessionsSelected: (ids: readonly string[]) => void;
  unreadSessionIds: ReadonlySet<string>;
  handleClearAllSessionUnread: () => void;
  setCtxMenu: Dispatch<SetStateAction<ContextMenuState>>;
  addProject: (autoTrust?: boolean) => void | Promise<void>;
  projectReorder: SidebarProjectReorderApi;
  openProjectMenu: (e: MouseEvent, proj: Project) => void;
  newChat: (project?: Project | null) => void | Promise<void>;
  onNewRemoteConversation?: (alias: string, cwd: string) => void;
  onImportedSessionsChanged?: () => void;
  relocateProject: (proj: Project) => void | Promise<void>;
  trustProject: (proj?: Project | null) => void | Promise<void>;
  viewingSessionId: string | null;
  busyIds: ReadonlySet<string>;
  planPendingSessionIds: ReadonlySet<string>;
  mutedSessionIds: ReadonlySet<string>;
  sessionNotesMap: Record<string, string | undefined>;
  sidebarSessionLabels: SidebarSessionRowLabels;
  sidebarShowRelativeTime: boolean;
  sidebarRowMetrics: { rowHeight: number; gap: number };
  buildSidebarWorktreeBadge: (
    s: SessionRow,
  ) => SidebarSessionWorktreeBadgeProp | null;
  onSidebarSessionOpen: (s: { id: string }) => void;
  onSidebarSessionContextMenu: (e: MouseEvent, s: { id: string }) => void;
  onSidebarSessionPin: (s: { id: string; pinned?: boolean }) => void;
  onSidebarSessionArchive: (s: { id: string; archived?: boolean }) => void;
  onSidebarSessionMenu: (e: MouseEvent, s: { id: string }) => void;
  onSidebarSessionRename: (s: { id: string }, title: string) => void;
  confirmBulkSetArchived: (archived: boolean) => void;
  deleteSessionsConfirm: (rows: SessionRow[]) => void;
};

export function WorkbenchSessionTree(props: WorkbenchSessionTreeProps) {
  const {
    tr,
    locale,
    sessions,
    historyOpen,
    setHistoryOpen,
    sessionSelectMode,
    selectedSessionIds,
    selectableSessionCount,
    enterSessionSelectMode,
    exitSessionSelectMode,
    toggleSessionSelected,
    toggleSessionsSelected,
    unreadSessionIds,
    handleClearAllSessionUnread,
    setCtxMenu,
    onNewRemoteConversation,
    onImportedSessionsChanged,
    viewingSessionId,
    busyIds,
    planPendingSessionIds,
    mutedSessionIds,
    sessionNotesMap,
    sidebarSessionLabels,
    sidebarShowRelativeTime,
    sidebarRowMetrics,
    buildSidebarWorktreeBadge,
    onSidebarSessionOpen,
    onSidebarSessionContextMenu,
    onSidebarSessionPin,
    onSidebarSessionArchive,
    onSidebarSessionMenu,
    onSidebarSessionRename,
    confirmBulkSetArchived,
    deleteSessionsConfirm,
  } = props;

  // "Show more" paging for the Chats list — key `orphans`.
  const [sessionPages, setSessionPages] = useState<SidebarPageMap>({});
  const toggleHistoryOpen = () => {
    setHistoryOpen((v) => !v);
    if (historyOpen) setSessionPages((m) => clearSidebarPage(m, "orphans"));
  };
  // Every chat is listed under Chats (older chats bound to a project folder too).
  const [pinnedSessions, orphanSessions] = useMemo(() => {
    const { pinned, rest } = partitionGlobalPinned(sessions);
    return [pinned, sortSessionsForSidebar(rest)] as const;
  }, [sessions]);
  const pinGroups = useMemo(
    () => groupPinnedByWorkspaceRun(pinnedSessions, NO_PROJECTS),
    [pinnedSessions],
  );
  const orphanSessionIds = orphanSessions.map((s) => s.id);
  const orphanAllSelected = areAllIdsSelected(
    selectedSessionIds,
    orphanSessionIds,
  );
  const session = { sessionId: viewingSessionId };

  return (
    <>
          <OverlayScroll
            className="sidebar__scroll"
            viewportClassName="sidebar__scroll-inner"
            syncTreeReveal
          >
            {pinGroups.map((group) => (
              <div
                className="tree-pinned"
                key={`${group.key}:${group.sessions[0]?.id ?? ""}`}
              >
                <div className="tree-l1">
                  <div
                    className="tree-l1__head"
                    aria-label={tr("sidebar.otherSessions")}
                  >
                    <span className="tree-l1__icon" aria-hidden>
                      <IconPin size={14} />
                    </span>
                    <span className="tree-l1__label">
                      {tr("sidebar.otherSessions")}
                    </span>
                  </div>
                </div>
                <div className="tree-l3-list-wrap">
                  <VirtualList
                    className="tree-l3-list"
                    items={group.sessions}
                    getKey={(s) => s.id}
                    rowHeight={sidebarRowMetrics.rowHeight}
                    gap={sidebarRowMetrics.gap}
                    scrollToKey={
                      session.sessionId &&
                      group.sessions.some((x) => x.id === session.sessionId)
                        ? session.sessionId
                        : null
                    }
                    renderItem={(s) => {
                      const working = busyIds.has(s.id);
                      const checked = selectedSessionIds.has(s.id);
                      const unread = unreadSessionIds.has(s.id);
                      const planPending = planPendingSessionIds.has(s.id);
                      const noteRaw = sessionNotesMap[s.id]?.trim() || "";
                      return (
                        <SidebarSessionRow
                          session={s}
                          variant="orphan"
                          active={session.sessionId === s.id}
                          working={working}
                          unread={unread}
                          planPending={planPending}
                          checked={checked}
                          selectMode={sessionSelectMode}
                          muted={mutedSessionIds.has(s.id)}
                          noteTitle={
                            noteRaw
                              ? notePreview(noteRaw) ||
                                sidebarSessionLabels.noteAria
                              : null
                          }
                          worktreeBadge={buildSidebarWorktreeBadge(s)}
                          showPinBadge={false}
                          labels={sidebarSessionLabels}
                          locale={locale}
                          showRelativeTime={sidebarShowRelativeTime}
                          onOpen={onSidebarSessionOpen}
                          onContextMenu={onSidebarSessionContextMenu}
                          onToggleSelect={toggleSessionSelected}
                          onPin={onSidebarSessionPin}
                          onArchive={onSidebarSessionArchive}
                          onMenu={onSidebarSessionMenu}
                          onRename={onSidebarSessionRename}
                        />
                      );
                    }}
                  />
                </div>
              </div>
            ))}
            <SshRemoteSessionRail
              t={tr}
              locale={locale}
              showRelativeTime={sidebarShowRelativeTime}
              onOpenSession={(id) => onSidebarSessionOpen({ id })}
              onNewConversation={onNewRemoteConversation}
              onImportedSessionsChanged={onImportedSessionsChanged}
            />

            {/* Orphans / history — block wrap so the reveal is not a flex item */}
            <div className="tree-orphan">
            <div className="tree-l1" style={{ marginTop: 8 }}>
              <button
                type="button"
                className="tree-l1__head"
                data-session-drop={SESSION_DROP_ORPHAN}
                aria-expanded={historyOpen}
                onClick={toggleHistoryOpen}
              >
                <span className="tree-l1__chevron" aria-hidden>
                  {historyOpen ? (
                    <IconChevronDown size={14} />
                  ) : (
                    <IconChevronRight size={14} />
                  )}
                </span>
                <span className="tree-l1__icon" aria-hidden>
                  <IconHome size={14} />
                </span>
                <span className="tree-l1__label">
                  {tr("sidebar.otherSessions")}
                </span>
              </button>
              {!sessionSelectMode && orphanSessionIds.length > 0 ? (
                <div className="tree-l1__actions">
                  <Tip label={tr("sidebar.select")}>
                    <button
                      type="button"
                      className="tree-l1__action"
                      aria-label={tr("sidebar.select")}
                      onClick={(e) => {
                        e.stopPropagation();
                        enterSessionSelectMode();
                      }}
                    >
                      <IconListCheck size={15} />
                    </button>
                  </Tip>
                  {unreadSessionIds.size > 0 || selectableSessionCount > 0 ? (
                    <SidebarProjectsMoreMenu
                      label={tr("sidebar.more")}
                      items={[
                        ...(unreadSessionIds.size > 0
                          ? [
                              {
                                id: "clearUnread" as const,
                                label: tr("session.clearAllUnread"),
                                onClick: () => handleClearAllSessionUnread(),
                              },
                            ]
                          : []),
                        ...(selectableSessionCount > 0
                          ? [
                              {
                                id: "archiveOlder" as const,
                                label: tr("sidebar.archiveOlder"),
                                onClick: (anchor: { x: number; y: number }) =>
                                  setCtxMenu({
                                    kind: "archive-older",
                                    x: anchor.x,
                                    y: anchor.y,
                                  }),
                              },
                            ]
                          : []),
                      ]}
                    />
                  ) : null}
                </div>
              ) : null}
              {sessionSelectMode && orphanSessionIds.length > 0 ? (
                <div className="tree-l1__actions tree-l1__actions--select-mode">
                  <button
                    type="button"
                    className={
                      "tree-l1__select-all" +
                      (orphanAllSelected ? " tree-l1__select-all--on" : "")
                    }
                    aria-label={
                      orphanAllSelected
                        ? tr("sidebar.deselectAllInGroup")
                        : tr("sidebar.selectAllInGroup")
                    }
                    aria-pressed={orphanAllSelected}
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleSessionsSelected(orphanSessionIds);
                    }}
                  >
                    <span
                      className={
                        "tree-l3__check" +
                        (orphanAllSelected ? " is-on" : "")
                      }
                      aria-hidden
                    >
                      {orphanAllSelected ? (
                        <IconCheck size={11} stroke={2.4} />
                      ) : null}
                    </span>
                    <span className="tree-l1__select-all-label">
                      {orphanAllSelected
                        ? tr("sidebar.deselectAllInGroup")
                        : tr("sidebar.selectAllInGroup")}
                    </span>
                  </button>
                </div>
              ) : null}
            </div>
            {orphanSessions.length > 0
              ? (() => {
                  const orphanActiveIndex = session.sessionId
                    ? orphanSessions.findIndex(
                        (x) => x.id === session.sessionId,
                      )
                    : -1;
                  const orphanVisibleCount = sidebarVisibleCount(
                    orphanSessions.length,
                    sessionPages.orphans ?? 0,
                    orphanActiveIndex,
                  );
                  const sortedOrphans = orphanSessions.slice(
                    0,
                    orphanVisibleCount,
                  );
                  return (
                    <SidebarTreeReveal open={historyOpen}>
                      <div className="tree-l3-list-wrap">
                      <VirtualList
                        className="tree-orphan-list"
                        items={sortedOrphans}
                        getKey={(s) => s.id}
                        rowHeight={sidebarRowMetrics.rowHeight}
                        gap={sidebarRowMetrics.gap}
                        scrollToKey={
                          session.sessionId &&
                          sortedOrphans.some(
                            (x) => x.id === session.sessionId,
                          )
                            ? session.sessionId
                            : null
                        }
                        renderItem={(s) => {
                          const working = busyIds.has(s.id);
                          const checked = selectedSessionIds.has(s.id);
                          const unread = unreadSessionIds.has(s.id);
                          const planPending =
                            planPendingSessionIds.has(s.id);
                          const noteRaw =
                            sessionNotesMap[s.id]?.trim() || "";
                          return (
                            <SidebarSessionRow
                              session={s}
                              variant="orphan"
                              active={session.sessionId === s.id}
                              working={working}
                              unread={unread}
                              planPending={planPending}
                              checked={checked}
                              selectMode={sessionSelectMode}
                              muted={mutedSessionIds.has(s.id)}
                              noteTitle={
                                noteRaw
                                  ? notePreview(noteRaw) ||
                                    sidebarSessionLabels.noteAria
                                  : null
                              }
                              worktreeBadge={buildSidebarWorktreeBadge(s)}
                              labels={sidebarSessionLabels}
                              locale={locale}
                              showRelativeTime={sidebarShowRelativeTime}
                              onOpen={onSidebarSessionOpen}
                              onContextMenu={onSidebarSessionContextMenu}
                              onToggleSelect={toggleSessionSelected}
                              onPin={onSidebarSessionPin}
                              onArchive={onSidebarSessionArchive}
                              onMenu={onSidebarSessionMenu}
                              onRename={onSidebarSessionRename}
                            />
                          );
                        }}
                      />
                      {orphanVisibleCount < orphanSessions.length ? (
                        <button
                          type="button"
                          className="tree-l3 tree-l3--more"
                          onClick={() =>
                            setSessionPages((m) =>
                              bumpSidebarPage(m, "orphans"),
                            )
                          }
                        >
                          {tr("sidebar.showMore")}
                        </button>
                      ) : null}
                      </div>
                    </SidebarTreeReveal>
                  );
                })()
              : null}
            </div>
          </OverlayScroll>

          {sessionSelectMode ? (
            <div className="sidebar-select-bar" role="toolbar">
              <span className="sidebar-select-bar__count">
                {tr("sidebar.selectedCount", {
                  n: selectedSessionIds.size,
                })}
              </span>
              <div className="sidebar-select-bar__actions">
                <button
                  type="button"
                  className="btn btn--ghost btn--sm"
                  onClick={exitSessionSelectMode}
                >
                  {tr("common.cancel")}
                </button>
                <button
                  type="button"
                  className="btn btn--ghost btn--sm"
                  disabled={selectedSessionIds.size === 0}
                  onClick={() => confirmBulkSetArchived(true)}
                >
                  {tr("sidebar.archiveSelected", {
                    n: selectedSessionIds.size,
                  })}
                </button>
                <button
                  type="button"
                  className="btn btn--ghost btn--sm btn--danger"
                  disabled={selectedSessionIds.size === 0}
                  onClick={() => {
                    const rows = sessions.filter((s) =>
                      selectedSessionIds.has(s.id),
                    );
                    deleteSessionsConfirm(rows);
                  }}
                >
                  {tr("sidebar.deleteSelected", {
                    n: selectedSessionIds.size,
                  })}
                </button>
              </div>
            </div>
          ) : null}

    </>
  );
}
