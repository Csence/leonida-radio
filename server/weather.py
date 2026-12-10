"""The weather in the listener's city, so the DJs' weather lines can match it. Uses Open-Meteo, which needs no API key.

  find_place(name)       look a city up: {'name', 'region', 'country', 'lat', 'lon'}, or None if there's no such place
  current(place)         the weather there now: {'code', 'label', 'isDay', 'temp', 'rain', 'sunny', 'utcOffset', 'time'},
                         cached for 20 minutes

The game's DJs have two kinds of weather line (stations.json tags them "weather": "good" or "bad"). The game says a bad
one when it rains, and a good one when the weather is sunny and it's between 9:00 and 15:59 (docs/TECHNICAL.md,
"Weather"). This only reports the two facts, rain and sunny; the player applies the rule with the city's local time
(utcOffset, in seconds).

Only what the listener typed (once, to find the place) and the place's coordinates are sent, to open-meteo.com.
Weather data by Open-Meteo.com (CC BY 4.0). Location data based on GeoNames.
"""
import json
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

GEOCODE_URL = 'https://geocoding-api.open-meteo.com/v1/search'
FORECAST_URL = 'https://api.open-meteo.com/v1/forecast'
TIMEOUT = 8          # seconds per request
FRESH = 20 * 60      # how long a reading is used before asking again
RETRY = 2 * 60       # after a failed refresh, wait this long before trying again
STALE_MAX = 3 * 3600 # an old reading stands in for a failed refresh this long at most, then the weather is unknown
USER_AGENT = 'leonida-radio (local radio player)'

# WMO weather interpretation codes, as Open-Meteo reports them -> (label, what it is for the DJs): 'sunny', 'bad' (rain,
# drizzle, snow, showers, thunder: the game's rain), or 'neutral'.
CODES = {
    0: ('Clear sky', 'sunny'), 1: ('Mainly clear', 'sunny'), 2: ('Partly cloudy', 'sunny'), 3: ('Overcast', 'neutral'),
    45: ('Fog', 'neutral'), 48: ('Freezing fog', 'neutral'),
    51: ('Light drizzle', 'bad'), 53: ('Drizzle', 'bad'), 55: ('Heavy drizzle', 'bad'),
    56: ('Freezing drizzle', 'bad'), 57: ('Heavy freezing drizzle', 'bad'),
    61: ('Light rain', 'bad'), 63: ('Rain', 'bad'), 65: ('Heavy rain', 'bad'),
    66: ('Freezing rain', 'bad'), 67: ('Heavy freezing rain', 'bad'),
    71: ('Light snow', 'bad'), 73: ('Snow', 'bad'), 75: ('Heavy snow', 'bad'), 77: ('Snow grains', 'bad'),
    80: ('Light showers', 'bad'), 81: ('Showers', 'bad'), 82: ('Heavy showers', 'bad'),
    85: ('Snow showers', 'bad'), 86: ('Heavy snow showers', 'bad'),
    95: ('Thunderstorm', 'bad'), 96: ('Thunderstorm with hail', 'bad'), 99: ('Thunderstorm with heavy hail', 'bad'),
}


class WeatherError(Exception):
    """The weather service couldn't be reached or gave an answer that couldn't be read."""


def _get(url, params):
    full = url + '?' + urllib.parse.urlencode(params)
    req = urllib.request.Request(full, headers={'User-Agent': USER_AGENT, 'Accept': 'application/json'})
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT) as res:
            return json.loads(res.read().decode('utf-8'))
    except urllib.error.HTTPError as e:
        raise WeatherError(f'The weather service answered {e.code}.') from e
    except (urllib.error.URLError, OSError, TimeoutError) as e:
        reason = getattr(e, 'reason', e)
        raise WeatherError(f'The weather service could not be reached ({reason}).') from e
    except ValueError as e:
        raise WeatherError('The weather service sent an answer that could not be read.') from e


def find_place(name):
    """The best match for a city name, or None when there's none."""
    name = ' '.join(str(name).split())
    if not name:
        return None
    data = _get(GEOCODE_URL, {'name': name, 'count': 1, 'language': 'en', 'format': 'json'})
    results = data.get('results') or []
    if not results:
        return None
    r = results[0]
    try:
        return {'name': r['name'], 'region': r.get('admin1') or '', 'country': r.get('country') or '',
                'lat': round(float(r['latitude']), 4), 'lon': round(float(r['longitude']), 4)}
    except (KeyError, TypeError, ValueError) as e:
        raise WeatherError('The weather service sent an answer that could not be read.') from e


_lock = threading.Lock()
_cache = {}   # (lat, lon) -> {'reading': {...} or None, 'at': monotonic time of the reading, 'tried': of the last try}


def current(place):
    """The weather at the place now, from the cache when it's recent. Raises WeatherError only when there's no reading
    at all; after a failed refresh the last reading is returned with 'stale': True."""
    key = (place['lat'], place['lon'])
    now = time.monotonic()
    with _lock:
        entry = _cache.get(key)
        if entry and entry['reading'] and now - entry['at'] < FRESH:
            return entry['reading']
        usable = entry and entry['reading'] and now - entry['at'] < STALE_MAX
        if entry and now - entry['tried'] < RETRY:
            if usable:
                return dict(entry['reading'], stale=True)
            raise WeatherError(entry['error'] or 'The weather service could not be reached.')
    try:
        data = _get(FORECAST_URL, {'latitude': place['lat'], 'longitude': place['lon'],
                                   'current': 'weather_code,is_day,temperature_2m', 'timezone': 'auto'})
        cur = data['current']
        code, is_day = int(cur['weather_code']), bool(cur['is_day'])
        label, what = CODES.get(code, (f'Weather code {code}', 'neutral'))
        reading = {'code': code, 'label': label, 'isDay': is_day, 'temp': cur.get('temperature_2m'),
                   'rain': what == 'bad', 'sunny': what == 'sunny', 'utcOffset': int(data.get('utc_offset_seconds') or 0),
                   'time': cur.get('time')}
    except (WeatherError, KeyError, TypeError, ValueError) as e:
        msg = str(e) if isinstance(e, WeatherError) else 'The weather service sent an answer that could not be read.'
        with _lock:
            prev = _cache.get(key, {})
            old, at = prev.get('reading'), prev.get('at', 0)
            _cache[key] = {'reading': old, 'at': at, 'tried': now, 'error': msg}
        if old and now - at < STALE_MAX:
            return dict(old, stale=True)
        raise WeatherError(msg) from e
    with _lock:
        _cache[key] = {'reading': reading, 'at': now, 'tried': now, 'error': None}
    return reading
