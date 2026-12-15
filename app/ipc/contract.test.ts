import type { Commands, CommandError, SearchHit, SearchStatus } from "./commands";

const book = "00".repeat(32);
const codes = [
  "invalid_input", "not_found", "ambiguous", "session_closed", "content_unavailable",
  "cancelled", "forbidden", "book", "storage", "search", "busy", "io", "internal",
] as const satisfies readonly CommandError["code"][];
const allCodes: Record<Exclude<CommandError["code"], typeof codes[number]>, never> = {};
void allCodes;

const locator = { book, path: "/index.htm", quote: { exact: "word" } };
const hit = {
  book,
  path: "/index.htm",
  title: "Sample",
  section_path: ["Chapter"],
  snippet: { text: "中😀word", highlights: [[3, 7]] },
  locator,
  match_count: 2,
  matches: [
    {
      snippet: { text: "中😀word", highlights: [[3, 7]] },
      locator: { ...locator, quote: { exact: "word", prefix: "中😀", suffix: "甲🦀word" } },
    },
    {
      snippet: { text: "甲🦀word", highlights: [[3, 7]] },
      locator: { ...locator, quote: { exact: "word", prefix: "中😀word甲🦀" } },
    },
  ],
  matches_total: 2,
  score: 2.5,
} satisfies SearchHit;

const opened = {
    info: {
      schema_version: 1,
      book,
      file: "sample.chm",
      title: "Sample",
      default_topic: null,
      lcid: null,
      entry_count: 4,
      keyword_count: 2,
      encoding: "UTF-8",
    },
    session: "sample-session",
    content_base: "chm://localhost/sample/",
    url: "chm://localhost/sample/index.htm",
    locator: null,
} satisfies Commands["open_book"]["result"];

export const wire = {
  library_add: [
    { path: "sample.chm" },
    { path: "moved.chm", expectedBook: book },
  ] satisfies Commands["library_add"]["args"][],
  open_book: [
    { path: "sample.chm" },
    { path: "sample.chm", locator },
    { path: "moved.chm", expectedBook: book, locator },
    { path: "moved.chm", expectedBook: book },
    { path: "sample.chm", recordOpen: true },
    { path: "moved.chm", expectedBook: book, recordOpen: false, locator },
    { path: "moved.chm", expectedBook: book, recordOpen: false },
  ] satisfies Commands["open_book"]["args"][],
  position_set: [
    { locator },
    { locator, firstReadSession: opened.session },
  ] satisfies Commands["position_set"]["args"][],
  opened,
  forked: {
    ...opened,
    session: "sample-fork",
    content_base: "chm://localhost/fork/",
    url: "chm://localhost/fork/index.htm",
  } satisfies Commands["fork_session"]["result"],
  page_target: {
    path: "/A.htm", query: "mode=one+two", fragment: "part",
    url: "chm://localhost/sample/A.htm?mode=one+two#part", exists: true,
  } satisfies Commands["resolve_page_target"]["result"],
  bookmarks: [
    { id: 4, locator, title: "Sample", created_at: 1, note: "记下" },
    { id: 5, locator, title: "Plain", created_at: 2 },
  ] satisfies Commands["bookmarks_list"]["result"],
  toc_expansion: [0, 29] satisfies Commands["toc_expansion_get"]["result"],
  alink: [
    { available: true, pages: [{ title: "Sample", path: "/index.htm", fragment: "part" }] },
    { available: false, pages: [] },
  ] satisfies Commands["alink_lookup"]["result"][],
  search: [
    { state: "running", progress: { books_done: 0, books_total: 2, pages_done: 1, pages_total: 3 } },
    {
      state: "finished",
      result: {
        schema_version: 1,
        groups: [{ book, total_pages: 2, hits: [hit] }],
        unavailable_books: ["11".repeat(32)],
      },
    },
    { state: "failed", error: { code: "internal" } },
    { state: "cancelled" },
  ] satisfies SearchStatus[],
  errors: codes.map(code => ({ code } satisfies CommandError)),
  external: {
    url: "https://example.invalid/",
    token: "sample-confirmation",
  } satisfies Commands["prepare_external_link"]["result"],
  external_open: { opened: false } satisfies Commands["open_external_link"]["result"],
  rejected: {
    type: "rejected",
    error: { code: "invalid_input" },
  } satisfies Commands["take_open_requests"]["result"][number],
};

export const args = {
  bookmark_update: { id: 4, patch: { note: null } },
  toc_expansion_get: { book },
  toc_expansion_set: { book, ids: [0, 29] },
  alink_lookup: { book, keywords: ["reading-room"] },
  fork_session: { session: "sample-session" },
  resolve_page_target: { session: "sample-session", href: "chm://localhost/sample/A.htm?mode=one+two#part" },
} satisfies { [K in "bookmark_update" | "toc_expansion_get" | "toc_expansion_set" | "alink_lookup" | "fork_session" | "resolve_page_target"]: Commands[K]["args"] };
