import { expect, test } from 'bun:test';
import {
  canonicalZone,
  isoDate,
  isoMinute,
  matchZones,
  shortDate,
  zoneAliases,
  zoneChoices,
  zoneLabel,
  zoneOffset,
} from './time';
import type { ZoneChoice } from './time';

test('times read as local ISO minutes in the given zone', () => {
  const at = Date.UTC(2026, 9, 20, 6, 51, 30);
  expect(isoMinute(at, 'UTC')).toBe('2026-10-20 06:51');
  expect(isoMinute(at, 'America/Los_Angeles')).toBe('2026-10-19 23:51');
  expect(isoDate(at, 'Asia/Tokyo')).toBe('2026-10-20');
});

test('legacy zone names read as their current names', () => {
  expect(canonicalZone('Asia/Calcutta')).toBe('Asia/Kolkata');
  expect(canonicalZone('Europe/Kiev')).toBe('Europe/Kyiv');
  expect(canonicalZone('UTC')).toBe('UTC');
});

test('a date in prose names the year only when it is not this one', () => {
  const now = Date.UTC(2026, 9, 29, 12);
  expect(shortDate(Date.UTC(2026, 9, 29, 7), 'America/Los_Angeles', now)).toBe('Oct 29');
  expect(shortDate(Date.UTC(2026, 9, 30, 1), 'America/Los_Angeles', now)).toBe('Oct 29');
  expect(shortDate(Date.UTC(2025, 2, 3, 12), 'UTC', now)).toBe('Mar 3, 2025');
});

test('a zone shows the offset it has at that instant, daylight saving included', () => {
  const winter = Date.UTC(2026, 0, 15, 12);
  const summer = Date.UTC(2026, 6, 15, 12);
  expect(zoneOffset('America/New_York', winter)).toBe('UTC−5');
  expect(zoneOffset('America/New_York', summer)).toBe('UTC−4');
  expect(zoneOffset('Europe/London', winter)).toBe('UTC+0');
  expect(zoneOffset('Europe/London', summer)).toBe('UTC+1');
  expect(zoneOffset('Asia/Kolkata', summer)).toBe('UTC+5:30');
  expect(zoneOffset('Pacific/Chatham', winter)).toBe('UTC+13:45');
  expect(zoneLabel('Asia/Tokyo', summer)).toBe('Tokyo · UTC+9');
  expect(zoneLabel('UTC', winter)).toBe('Coordinated Universal Time · UTC+0');
});

test('the picker lists this device first, then every other zone by city, UTC included and legacy names not', () => {
  const zones = zoneChoices('Asia/Tokyo', 'America/New_York');
  const ids = zones.map(zone => zone.id);
  expect(zones[0]).toMatchObject({ id: 'Asia/Tokyo', city: 'Tokyo', device: true });
  expect(new Set(ids).size).toBe(ids.length);
  expect(ids).toContain('UTC');
  expect(ids).toContain('America/New_York');
  for (const legacy of Object.keys(zoneAliases)) expect(ids).not.toContain(legacy);
  const cities = zones.slice(1).map(zone => zone.city);
  expect(cities).toEqual([...cities].sort(new Intl.Collator().compare));
});

test('a zone this runtime does not name is still listed by its city, and the device zone still leads', () => {
  const zones = zoneChoices('Nowhere/Device_Town', 'Nowhere/Current_Town');
  expect(zones[0]).toMatchObject({ id: 'Nowhere/Device_Town', city: 'Device Town', device: true });
  expect(zones.filter(zone => zone.id === 'Nowhere/Current_Town')).toHaveLength(1);
  const cities = zones.slice(1).map(zone => zone.city);
  expect(cities).toEqual([...cities].sort(new Intl.Collator().compare));
});

const offsets: Record<string, string> = {
  'Asia/Tokyo': 'UTC+9',
  'Asia/Seoul': 'UTC+9',
  'Asia/Kolkata': 'UTC+5:30',
  'America/New_York': 'UTC−5',
};
const find = (zones: ZoneChoice[], query: string, offsetOf = (id: string) => offsets[id] ?? 'UTC+0') =>
  matchZones(zones, query, offsetOf).map(zone => zone.id);

test('a search finds a zone by city, id or Device in any case, and one at the end of the list', () => {
  const zones = zoneChoices('Asia/Tokyo', 'America/New_York');
  expect(matchZones(zones, '   ', () => 'UTC+0')).toBe(zones);
  expect(find(zones, 'NEW york')).toContain('America/New_York');
  expect(find(zones, 'new_york')).toEqual(find(zones, 'new york'));
  expect(find(zones, 'asia/seoul')).toEqual(['Asia/Seoul']);
  expect(find(zones, 'device')).toEqual(['Asia/Tokyo']);
  const last = zones.at(-1)!;
  expect(find(zones, last.city)).toContain(last.id);
});

test('a search reads offsets only when it can touch one', () => {
  const zones = zoneChoices('Asia/Tokyo', 'America/New_York');
  let read = 0;
  const counted = (id: string) => {
    read++;
    return offsets[id] ?? 'UTC+0';
  };
  for (const query of ['tokyo', 'asia/', 'Device', 'u', 'tc', 'utc']) matchZones(zones, query, counted);
  expect(read).toBe(0);
  expect(find(zones, '+9', counted)).toEqual(expect.arrayContaining(['Asia/Tokyo', 'Asia/Seoul']));
  expect(read).toBeGreaterThan(0);
  expect(find(zones, '+9')).not.toContain('Asia/Kolkata');
  expect(find(zones, 'utc+5:30')).toContain('Asia/Kolkata');
  expect(find(zones, '−5')).toContain('America/New_York');
  expect(find(zones, 'tokyo · utc')).toEqual(['Asia/Tokyo']);
});

test('a search reads each row as it is shown: its label, its id and Device', () => {
  const at = Date.UTC(2026, 6, 15, 12);
  const zones = zoneChoices('Asia/Tokyo', 'America/New_York');
  const rows = zones.map(zone => ({
    id: zone.id,
    shown: `${zoneLabel(zone.id, at)} ${zone.id} ${zone.device ? 'device' : ''}`.toLocaleLowerCase().replace(/_/g, ' '),
  }));
  const queries = ['', 'u', 'tc', 'utc', 'a', 'ASIA/', 'kolkata', 'new_york', 'device', 'tokyo device', 'tokyo ·'];
  queries.push('· utc', 'o · u', '+5:30', 'utc+9', '−5', '-5', '10', ':45', 'zzz');
  for (const query of queries) {
    const needle = query.trim().toLocaleLowerCase().replace(/_/g, ' ');
    expect(find(zones, query, id => zoneOffset(id, at))).toEqual(
      rows.filter(row => row.shown.includes(needle)).map(row => row.id),
    );
  }
});
