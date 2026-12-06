# Privacy policy and terms of use

Glass Desktop is a desktop shell for Windows that runs only on your own PC. It has no server, no account, no
analytics and no ads. Nothing you do in Glass is sent to the author.

Last updated: 7 December 2026.

## Google Calendar

Glass can add events to your Google Calendar when you click a day in the menu bar calendar and type an event.

- **What it asks for:** one permission, `https://www.googleapis.com/auth/calendar.events`.
- **What it uses it for:** only to create the events you type (title, date and time) in your primary calendar. Glass does
  not read, change or delete your events through this permission. Events shown in Glass come from the private iCal
  link you paste into Glass Settings yourself.
- **Where your data goes:** straight from your PC to Google (`oauth2.googleapis.com`, `www.googleapis.com`). It is not
  sent anywhere else or shared with anyone.
- **What is stored:** the sign-in token and your Cloud project's client secret, encrypted with Windows DPAPI so only
  your Windows account on your PC can read them. Event titles, tokens and codes are never written to Glass's logs.
- **How to remove access:** Glass Settings > Calendar > Disconnect (this also revokes the token at Google), or
  remove the app at https://myaccount.google.com/permissions.

Glass's use and transfer of information received from Google APIs adheres to the
[Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy), including
the Limited Use requirements.

## Other online services

Glass contacts these services only for the feature named, and only with the data shown:

| Service | Feature | What is sent |
|---|---|---|
| Open-Meteo (`open-meteo.com`) | Weather widget | The city name you search for, then its coordinates |
| LRCLIB (`lrclib.net`) | Lyrics | The playing song's title, artist and length |
| ESPN (`site.api.espn.com`) | Live scores | Nothing personal (a public scoreboard request) |
| ExchangeRate-API (`open.er-api.com`) | Currency in Spotlight | Nothing personal |
| Free Dictionary API (`api.dictionaryapi.dev`) | Definitions in Spotlight | The word you look up |

Links you choose to open (web searches, meeting links, websites) open in your own browser, under that site's own
privacy policy.

## On your PC

Settings, the calendar link you paste, and the error log stay in files on your PC and are never uploaded. You can
delete them at any time.

## Terms of use

Glass is free, open-source software, provided "as is", without warranty of any kind, under the licence in
[LICENSE](LICENSE). You use it at your own risk. You are responsible for your own Google Cloud project and key.

## Contact

Questions or problems: open an issue at https://github.com/hadihans202-debug/glass-desktop/issues.
