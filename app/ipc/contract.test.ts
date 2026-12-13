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
  match_count: 1,
  score: 2.5,
} satisfies SearchHit;

export const wire = {
  opened: {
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
  } satisfies Commands["open_book"]["result"],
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
