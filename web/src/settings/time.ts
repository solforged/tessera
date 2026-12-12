import { createMemo } from 'solid-js';
import type { Accessor } from 'solid-js';
import type { WorkshopClient } from '../document/contract';

/** Legacy IANA names Intl may still report, and the names Tessera shows instead. */
export const zoneAliases: Record<string, string> = {
  'Africa/Asmera': 'Africa/Asmara',
  'Asia/Calcutta': 'Asia/Kolkata',
  'Asia/Katmandu': 'Asia/Kathmandu',
  'Asia/Saigon': 'Asia/Ho_Chi_Minh',
  'Asia/Rangoon': 'Asia/Yangon',
  'Europe/Kiev': 'Europe/Kyiv',
  'America/Godthab': 'America/Nuuk',
  'Pacific/Truk': 'Pacific/Chuuk',
  'Pacific/Ponape': 'Pacific/Pohnpei',
  'Pacific/Enderbury': 'Pacific/Kanton',
};

export function canonicalZone(value: string): string {
  const canonical = zoneAliases[value] ?? new Intl.DateTimeFormat('en', { timeZone: value }).resolvedOptions().timeZone;
  return zoneAliases[canonical] ?? canonical;
}

export const deviceZone = () => canonicalZone(Intl.DateTimeFormat().resolvedOptions().timeZone);

/** The workshop's journal zone, or this device's while it has none. */
export function workshopZone(workshop: WorkshopClient): Accessor<string> {
  const device = deviceZone();
  return createMemo(() => canonicalZone(workshop.settings()?.time_zone ?? device));
}

/** `2026-10-20 06:51`: a local ISO date and 24-hour minute in `zone`. Settings and History write every time this way. */
export function isoMinute(value: number, zone: string): string {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone: zone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(value);
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find(value => value.type === type)!.value;
  return `${part('year')}-${part('month')}-${part('day')} ${part('hour')}:${part('minute')}`;
}

/** `2026-10-20`, in `zone`. */
export function isoDate(value: number, zone: string): string {
  return isoMinute(value, zone).slice(0, 10);
}

/** `Oct 29`, or `Oct 29, 2025` in a year other than `now`'s: a date in prose, in `zone`. */
export function shortDate(value: number, zone: string, now = Date.now()): string {
  const year = (at: number) => new Intl.DateTimeFormat('en', { timeZone: zone, year: 'numeric' }).format(at);
  return new Intl.DateTimeFormat('en', {
    timeZone: zone,
    month: 'short',
    day: 'numeric',
    ...(year(value) === year(now) ? {} : { year: 'numeric' }),
  }).format(value);
}

/** A zone the time zone picker lists. */
export interface ZoneChoice {
  id: string;
  /** `Tokyo`; UTC reads `Coordinated Universal Time`. */
  city: string;
  /** This device's own zone, which leads the list. */
  device?: true;
  /** What a search reads, in lower case: the city, then the id and, for the device's zone, `device`. The first search builds it. */
  text?: { head: string; tail: string };
}

/** `Tokyo` for `Asia/Tokyo`: the last part of a name, and UTC in full. */
export function zoneCity(zone: string): string {
  return zone === 'UTC' ? 'Coordinated Universal Time' : zone.split('/').at(-1)!.replace(/_/g, ' ');
}

// A formatter takes far longer to build than to use, so each zone keeps its own once it has been read.
const offsetFormats = new Map<string, Intl.DateTimeFormat>();

/** `UTC+5:30`, `UTC−8` or `UTC+0`: `zone`'s offset from UTC at `at`, with daylight saving as it stands then. */
export function zoneOffset(zone: string, at: number): string {
  let format = offsetFormats.get(zone);
  if (!format) {
    format = new Intl.DateTimeFormat('en', { timeZone: zone, timeZoneName: 'shortOffset' });
    offsetFormats.set(zone, format);
  }
  const offset = format.formatToParts(at).find(part => part.type === 'timeZoneName')!.value;
  return `${offset.replace(/^GMT/, 'UTC').replace('-', '−')}${offset === 'GMT' || offset === 'UTC' ? '+0' : ''}`;
}

/** `Tokyo · UTC+9`: a zone's city and its offset at `at`. */
export const zoneLabel = (zone: string, at: number) => `${zoneCity(zone)} · ${zoneOffset(zone, at)}`;

let catalog: ZoneChoice[] | undefined;
let collator: Intl.Collator | undefined;
const byCity = (a: ZoneChoice, b: ZoneChoice) =>
  (collator ??= new Intl.Collator()).compare(a.city, b.city) || (a.id < b.id ? -1 : 1);
const choice = (id: string): ZoneChoice => ({ id, city: zoneCity(id) });

/** Every zone this runtime names, and UTC, by city. Naming and sorting hundreds of zones happens once, not on each opening. */
function zoneCatalog(): ZoneChoice[] {
  catalog ??= [...new Set([...Intl.supportedValuesOf('timeZone').map(id => zoneAliases[id] ?? id), 'UTC'])]
    .map(choice)
    .sort(byCity);
  return catalog;
}

/** The picker's zones: this device's first, then the rest by city. The device's zone and `current` are listed even when this runtime does not name them. */
export function zoneChoices(device: string, current: string): ZoneChoice[] {
  const named = zoneCatalog();
  const unnamed = [...new Set([device, current])].filter(id => !named.some(zone => zone.id === id));
  const all = unnamed.length ? [...named, ...unnamed.map(choice)].sort(byCity) : named;
  const own = all.find(zone => zone.id === device)!;
  return [{ id: own.id, city: own.city, device: true }, ...all.filter(zone => zone !== own)];
}

const lower = (text: string) => text.toLocaleLowerCase().replace(/_/g, ' ');

/**
 * The zones a search finds, reading what each row shows: its city, its offset, its id and, for the device's zone, `device`.
 * An offset costs a formatter per zone, so one is read only when the search can touch it: it names a digit, a sign, a
 * colon or the dot between city and offset. Every offset begins `UTC`, so a search inside that word finds every zone.
 */
export function matchZones(zones: ZoneChoice[], query: string, offsetOf: (zone: string) => string): ZoneChoice[] {
  const needle = lower(query.trim());
  if (!needle || 'utc'.includes(needle)) return zones;
  const reading = /[\d+−:·]/.test(needle);
  return zones.filter(zone => {
    const { head, tail } = (zone.text ??= {
      head: lower(zone.city),
      tail: ` ${lower(zone.id)} ${zone.device ? 'device' : ''}`,
    });
    return (
      head.includes(needle) ||
      tail.includes(needle) ||
      (reading && `${head} · ${lower(offsetOf(zone.id))}${tail}`.includes(needle))
    );
  });
}
