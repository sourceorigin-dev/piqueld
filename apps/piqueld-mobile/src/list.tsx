import type { Simulation } from "./simulation.ts";
import type { Client } from "@piqueld/client";
import { skipToken, useInfiniteQuery } from "@tanstack/react-query";
import { useIsFocused } from "expo-router";
import type { ReactNode } from "react";
import { ActivityIndicator, SectionList, StyleSheet, View } from "react-native";

import {
  Problem,
  profiles,
  ReadFailed,
  useRefreshControl,
  type ViewProfile,
} from "./profileScreen.tsx";
import type { Page } from "./profiles.ts";
import { Unreachable } from "./session.ts";
import { usePalette } from "./theme.ts";
import { reportFailure, Button, Heading, Loading, Section, useGutter } from "./ui.tsx";

interface Source<T, C extends string | number> {
  profile: ViewProfile;
  /** The cache key, with every filter that changes what the daemon returns. */
  resource: string;
  load: (client: Client, signal: AbortSignal, cursor: C | undefined) => Promise<Page<T, C>>;
  /** What the sample installation shows. */
  sample: (simulation: Simulation) => T[];
  /** How often to read a list of one page again, in milliseconds. */
  interval?: number;
}

/** A list the daemon returns in pages, and how to read the next one. */
export interface Pages<T> {
  items: T[] | undefined;
  error: Error | null;
  /** Whether a page after the last one exists. */
  more: boolean;
  reading: boolean;
  next: () => void;
  retry: () => void;
}

/** Read a list page by page while this screen is in front. */
export function usePages<T, C extends string | number = string>({
  profile,
  resource,
  load,
  sample,
  interval,
}: Source<T, C>): Pages<T> {
  const focused = useIsFocused();
  const live = profile.origin !== undefined;
  const query = useInfiniteQuery(
    live
      ? {
          ...profiles.pages(profile, resource, load),
          subscribed: focused,
          refetchInterval: ({ state }) =>
            interval !== undefined && state.data?.pages.length === 1 ? interval : false,
        }
      : {
          queryKey: [profile.id],
          queryFn: skipToken,
          initialPageParam: {},
          getNextPageParam: () => undefined,
        },
    profiles.queries,
  );
  if (!live)
    return {
      items: sample(profile.simulation),
      error: null,
      more: false,
      reading: false,
      next: () => undefined,
      retry: () => undefined,
    };
  return {
    items: query.data?.pages.flatMap((page) => page.items),
    error: query.error,
    more: query.hasNextPage,
    reading: query.isFetching,
    next: () => {
      if (!query.isFetching) query.fetchNextPage().catch(reportFailure);
    },
    retry: () => {
      (query.isFetchNextPageError ? query.fetchNextPage() : query.refetch()).catch(reportFailure);
    },
  };
}

/**
 * A screen that is one long list, reading the next page as its end comes
 * near. Only the rows on display are drawn, so it stays quick at any length.
 */
export function List<T>({
  pages,
  label,
  rowKey,
  row,
  group,
  matches,
  header,
  empty,
}: {
  pages: Pages<T>;
  /** What the rows are, in the plural, such as "events". */
  label: string;
  rowKey: (item: T) => string;
  row: (item: T) => ReactNode;
  /** The heading an item goes under, for items already in order. */
  group?: (item: T) => string;
  /** Narrows the rows that were read. The next page is then read only on request. */
  matches?: ((item: T) => boolean) | undefined;
  header?: ReactNode;
  /** Shown in place of the rows when there are none. */
  empty: ReactNode;
}) {
  const palette = usePalette();
  const gutter = useGutter();
  const refreshControl = useRefreshControl();
  const { items, error, more, reading } = pages;
  const offline = items !== undefined && error instanceof Unreachable;
  const shown = error === null || offline ? items : undefined;
  const sections: { title: string; data: T[] }[] = [];
  for (const item of shown ?? []) {
    if (matches?.(item) === false) continue;
    const title = group?.(item) ?? "";
    const last = sections.at(-1);
    if (last?.title === title) last.data.push(item);
    else sections.push({ title, data: [item] });
  }
  return (
    <SectionList
      {...(refreshControl === undefined ? {} : { refreshControl })}
      sections={sections}
      keyExtractor={rowKey}
      contentInsetAdjustmentBehavior="automatic"
      keyboardDismissMode="on-drag"
      keyboardShouldPersistTaps="handled"
      stickySectionHeadersEnabled={false}
      style={{ backgroundColor: palette.page }}
      contentContainerStyle={[styles.content, gutter]}
      onEndReachedThreshold={0.6}
      onEndReached={() => {
        if (more && matches === undefined && error === null) pages.next();
      }}
      ListHeaderComponent={
        <View style={styles.header}>
          <Problem />
          {header}
          {header === undefined ? null : <View />}
        </View>
      }
      ListEmptyComponent={
        error !== null && !offline ? undefined : items === undefined ? (
          <Loading label={label} />
        ) : reading && more ? undefined : (
          <>{empty}</>
        )
      }
      ListFooterComponent={
        error !== null ? (
          <View style={styles.footer}>
            <ReadFailed
              label={items === undefined ? label : `more ${label}`}
              error={error}
              reading={reading}
              retry={pages.retry}
            />
          </View>
        ) : more && matches !== undefined ? (
          <View style={styles.footer}>
            <Section>
              <Button
                title={reading ? "Searching…" : `Search older ${label}`}
                disabled={reading}
                onPress={pages.next}
              />
            </Section>
          </View>
        ) : more ? (
          <ActivityIndicator style={styles.footer} />
        ) : undefined
      }
      renderSectionHeader={({ section }) =>
        section.title === "" ? null : (
          <View style={[styles.title, section !== sections[0] && styles.later]}>
            <Heading title={section.title} />
          </View>
        )
      }
      renderItem={({ item, index, section: { data } }) => (
        <View
          style={[
            styles.item,
            { backgroundColor: palette.surface },
            index === 0 && styles.first,
            index === data.length - 1 && styles.last,
          ]}
        >
          {index === 0 ? null : (
            <View style={[styles.separator, { backgroundColor: palette.line }]} />
          )}
          {row(item)}
        </View>
      )}
    />
  );
}

const styles = StyleSheet.create({
  content: { paddingTop: 8, paddingBottom: 40 },
  header: { gap: 16 },
  footer: { paddingTop: 20 },
  title: { paddingBottom: 9 },
  later: { paddingTop: 26 },
  item: { overflow: "hidden", borderCurve: "continuous" },
  first: { borderTopLeftRadius: 24, borderTopRightRadius: 24 },
  last: { borderBottomLeftRadius: 24, borderBottomRightRadius: 24 },
  separator: { height: StyleSheet.hairlineWidth, marginLeft: 16 },
});
