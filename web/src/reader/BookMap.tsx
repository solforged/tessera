import { createMemo, For, Show } from 'solid-js';
import type { Citation } from '../api/types';
import { chapterPlace, chapterShare, type Chapter } from './book-map';
import './book-map.css';

/**
 * The whole book as one rule of chapter segments sized by length, filled to the reading point, with highlights as
 * dots above it. `at` and each highlight's `at` are character offsets; chapters come from `bookChapters`. The fill,
 * the tick and the dots are each placed inside the segment of their own chapter by their share of it, so they stay
 * on the same chapter whatever the gaps and minimum widths do to the segments' widths.
 */
export function BookMap(props: {
  chapters: readonly Chapter[];
  length: number;
  at: number;
  highlights?: readonly { at: number; color: Citation['color'] }[];
  large?: boolean;
  label?: string;
}) {
  const percent = (share: number) => `${(share * 100).toFixed(2)}%`;
  const here = createMemo(() => chapterPlace(props.chapters, props.at));
  const marks = createMemo(() => {
    const byChapter = new Map<number, { share: number; color: Citation['color'] }[]>();
    for (const mark of props.highlights ?? []) {
      const place = chapterPlace(props.chapters, mark.at);
      if (!place) continue;
      const list = byChapter.get(place.index);
      if (list) list.push({ share: place.share, color: mark.color });
      else byChapter.set(place.index, [{ share: place.share, color: mark.color }]);
    }
    return byChapter;
  });
  return (
    <div
      class="book-map"
      classList={{ 'book-map-large': props.large }}
      role="img"
      aria-label={props.label ?? `${Math.round((props.at / (props.length || 1)) * 100)}% read`}
    >
      <For each={props.chapters}>
        {(chapter, index) => (
          <span class="book-map-chapter" style={{ flex: `${Math.max(0, chapter.end - chapter.start)} 1 0` }}>
            <span class="book-map-track">
              <i style={{ width: percent(chapterShare(chapter, props.at)) }} />
            </span>
            <For each={marks().get(index())}>
              {mark => (
                <b
                  class={`book-map-mark highlight-color-${mark.color ?? 'none'}`}
                  style={{ left: percent(mark.share) }}
                />
              )}
            </For>
            <Show when={here()?.index === index() && here()}>
              {place => <b class="book-map-here" style={{ left: percent(place().share) }} />}
            </Show>
          </span>
        )}
      </For>
    </div>
  );
}
