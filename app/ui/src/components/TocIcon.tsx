import { Book, BookOpen, BookText, CircleHelp, FileText, Film, Folder, FolderOpen, Globe, Image, Info, Lightbulb, Link, List, Mail, Music, Notebook, Volume2, Wrench, type LucideIcon } from "lucide-react";

// HTML Help 的内置图像编号从 1 起。书和文件夹按展开状态切换，其余成对表示普通与新增主题。
const symbols: LucideIcon[] = [FileText, Globe, Globe, Info, Link, BookText, Mail, Mail, Image, Volume2, Music, Film, List, Lightbulb, Notebook, Wrench];

/** 保留作者指定的图标，不根据标题、扩展名或是否有正文推断补充章节。 */
export function TocIcon({ image, open, branch }: { image: number | null | undefined; open: boolean; branch: boolean }) {
  const id = image && image >= 1 && image <= 42 ? image : branch ? 1 : 9;
  const expanded = branch ? open : id % 2 === 0;
  const Glyph = id <= 4 ? (expanded ? BookOpen : Book) : id <= 8 ? (expanded ? FolderOpen : Folder) : symbols[Math.floor((id - 11) / 2)] ?? CircleHelp;
  const question = id === 9 || id === 10;
  const marked = id <= 8 ? (id - 1) % 4 >= 2 : id % 2 === 0;
  return (
    <span className="toc-icon" aria-hidden="true" data-toc-icon={id} data-new={marked || undefined}>
      {question ? (
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
          <path d="M3 1h6l4 4v10H3z" fill="#fafcff" stroke="#919ba9" strokeLinejoin="round" />
          <path d="M9 1v4h4" stroke="#919ba9" />
          <path d="M6.3 7.8a1.7 1.7 0 1 1 2.6 1.4q-.9.5-.9 1.3M8 12.5v.1" stroke="#225aad" strokeWidth="1.55" strokeLinecap="round" />
        </svg>
      ) : <Glyph size={15} strokeWidth={1.7} />}
    </span>
  );
}
