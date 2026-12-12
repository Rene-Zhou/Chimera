/** Vite 的 `?raw` 导入：以字符串读入文件内容（测试用来读取 tokens.css）。 */
declare module "*?raw" {
  const content: string;
  export default content;
}
