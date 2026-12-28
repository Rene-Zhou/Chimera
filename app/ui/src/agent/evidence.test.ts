import { expect, it } from "vitest";
import type { StoredMessage } from "./types";
import { historyCandidates } from "./evidence";

/** 每轮 8 本不重复的来源书，按时间先后排列。 */
const history = (turns: number): StoredMessage[] => Array.from({ length: turns }, (_, i): StoredMessage[] => [
  { v: 1, role: "user", text: `问 ${i}`, context: [] },
  { v: 1, role: "assistant", answer: {
    text: `答 ${i}`, steps: [], citations: [], requests: [], status: "complete", grounding: "uncited",
    sources: Array.from({ length: 8 }, (_, n) => (i * 8 + n).toString(16).padStart(64, "0")),
  } },
]).flat();

it("历史来源书过多时只取最近的轮次，不超出单次授权的上限", () => {
  expect(historyCandidates(history(10))).toMatchObject({ turns: { length: 10 }, books: { length: 80 } });
  const { turns, books } = historyCandidates(history(40));
  expect(books).toHaveLength(200);
  expect(turns).toHaveLength(25);
  expect(turns[0]?.question).toBe("问 39");
});
