# NotchMonard — idei de îmbunătățire (dec. 2026)

Rezultatul analizei pe tot proiectul. Secțiunea 1 e deja implementată; restul sunt propuneri ordonate după valoare/efort.

## 1. Implementat în această sesiune

| Problemă | Cauza găsită | Ce s-a schimbat |
|---|---|---|
| Fereastra focusată sare pe prima poziție în taskbar | Lista venea direct din `EnumWindows`, care întoarce ordinea Z (fereastra activă e prima) | Ordine stabilă după momentul deschiderii; ferestrele aceleiași aplicații rămân grupate (`stable_order_apps`, cu test) |
| AnyDesk se lipește de bară/notch | În modul „Replace Windows taskbar”, Explorer rescrie work area-ul cu banda taskbar-ului nativ ascuns (48 px logici = 60 px la 125%). Watchdog-ul tolera ±2 px, deci 60 față de 62 nu era detectat. Ferestrele maximizate *după* rezervare nu mai erau verificate, iar fereastra corectată o dată era exceptată pentru totdeauna | Orice intruziune în banda rezervată e tratată ca drift. Watchdog la 500 ms pentru ferestrele maximizate pe monitorul principal (oprit în fullscreen). Până la 3 reîncercări pentru aplicațiile care își pun singure rect-ul înapoi. Broadcast `WM_SETTINGCHANGE` limitat (max 1 la 5 s) pentru aplicațiile care țin work area-ul în cache. Eliminat `46px` hard-codat |
| Nu se vede conexiunea la internet | Nu exista cod de rețea | Serviciu nou `services/network.rs`: Wi-Fi (SSID + semnal), Ethernet, celular, Internet da/nu, IPv4. Iconiță în taskbar (arce Wi-Fi după semnal, topologie pentru cablu, punct portocaliu = „fără Internet”). Click: lista de rețele Windows; click dreapta: setările de rețea |
| Settings în 3 locuri + „Detach” inutil | — | Scoase rotița și butonul Detach din zona ceasului. Drag-ul de pe grip detașează; **click dreapta pe grip** schimbă marginea. Settings rămâne în header-ul Island, tray, Alt+Shift+S și căutarea din Start |
| Start: dubluri, fără iconițe reale | Lista Quick Actions dubla Island-ul; plăcile afișau monograme („NO”, „TE”) | Iconițe reale ale aplicațiilor. Bandă „glance” cu CPU/RAM/Disc/Uptime (click → Task Manager). „Recent files” (Recent-ul shell-ului, cu iconițe și vechime). Footer: All apps + Lock / Sleep / Restart / Shut down (Restart și Shut down cer al doilea click în 3.5 s). Toate acțiunile vechi rămân în căutare |
| Clipboard: scroll orizontal, prea rapid pe touchpad | Fiecare mesaj de wheel muta o pagină întreagă, indiferent de delta. Un touchpad trimite zeci de mesaje mici | Grilă verticală (Cards: 3 coloane, Compact: 2) cu scroll în pixeli. Pas proporțional cu delta, plafonat la o treaptă per mesaj, iar ținta nu poate fugi mai mult de ~96 px înaintea poziției vizibile. Glisare lină, scrollbar, `reduce_motion` respectat |
| Text stricat „В·”, „вЂ”” în taskbar | Fișier salvat cu altă codificare | Reparat |

## 1b. Implementat în runda a doua (verificat vizual în aplicație)

- **Scroll proporțional în toate listele** (Files, Downloads, Mixer, Processes/Ports, Agents, VPN). Un notch de mouse înseamnă tot un rând. Pe touchpad deltele mici se acumulează la jumătate de viteză, așa că un swipe de 1 cm mută 1–2 rânduri.
- **Clipboard, click dreapta pe card**: Copy · Pin/Unpin · **Extract text (OCR)** pentru imagini · Open file location pentru fișiere · **Delete from history**.
  - OCR-ul folosește motorul local din Windows (`Windows.Media.Ocr`) și păstrează rândurile.
  - Textul extras devine elementul activ din clipboard.
- **Gruparea ferestrelor în taskbar**: o singură iconiță pe aplicație, cu badge (2, 3, … 9+).
  - Click aduce în față fereastra folosită cel mai recent.
  - Click din nou, cât timp aplicația e în față, trece la următoarea fereastră a ei.
  - Se poate opri din Settings › Taskbar › „Group windows of the same app”.
- **Start, căutare inteligentă**:
  - `=12*7` sau `2+3*4` → calculator; Enter copiază rezultatul.
  - „bluetooth”, „wifi”, „display”, „sunet”… → pagina potrivită din Setările Windows (25 de pagini).
  - Căutarea pe web e mereu ultima opțiune; `?ceva` o pune prima.
- **Start**: iconițele fișierelor recente arată tipul fișierului, fără săgeata de shortcut. Iconița de Power desenată corect.
- **Skill-ul de build** a fost copiat în `.claude/skills/win11notch-build-run/`. Am corectat flag-ul de smoke test (`--smoke-test 1500`; vechiul `--smoke-test-ms` pornea o instanță normală care nu se mai oprea).

## 1c. Implementat în runda a treia (verificat vizual în aplicație)

- **Butoanele din taskbar sunt acum open/close.**
  - Wi-Fi: al doilea click pe iconiță închide fereastra Windows de rețele. Un click oriunde altundeva pe bară o închide și el. Fereastra nu se mai redeschide.
  - Ceas, notificări, CPU/RAM, volum și media: al doilea click închide Island-ul dacă tab-ul respectiv e deja deschis.
  - Click dreapta pe ceas (Notification Center) și pe Start (Start-ul Windows): un al doilea click le închide.
  - Cauza: bara are `WS_EX_NOACTIVATE`, deci click-urile pe ea nu iau focusul de la fereastra Windows, care se închide doar când pierde focusul. Acum NotchMonard ține minte ce a deschis și redă focusul ferestrei active dinainte (sau desktopului). Merge și cu o aplicație pe tot ecranul.
- **Iconița Wi-Fi e mai mică**, aceeași dimensiune ca volumul.
- **Live Activities în notch-ul strâns:**
  - **descărcare în curs**: numele fișierului, mărimea, viteza live (de ex. „8.0 MB · 1.2 MB/s”) și o bară animată. Click deschide tab-ul Downloads;
  - **puncte de confidențialitate**, ca pe iPhone: verde = camera e folosită, portocaliu = microfonul e folosit (din registrul `CapabilityAccessManager`, la 2 s);
  - **baterie**: „Charging” la conectarea încărcătorului, „On battery” la deconectare, avertisment la 20% și 10%.
- **Start, aplicații din Store**: căutarea vede acum tot ce e în `shell:AppsFolder` (pe PC-ul tău 259 de aplicații, dintre care 49 din Store), cu iconițele lor reale.
- **Start, căutare de fișiere**:
  - index propriu, rapid, al numelor de fișiere și foldere din Desktop, Documents, Downloads, Pictures, Videos, Music și OneDrive;
  - la tine: 7 370 de intrări în 0,18 s. Se reîmprospătează la 10 minute, la deschiderea meniului;
  - rezultatele arată folderul părinte („New Text Document.txt · Desktop”);
  - fișierele modificate recent sunt puse mai sus;
  - ultimul rând deschide căutarea completă în Explorer (`search-ms:`).
- **Iconițe reale** în toate rezultatele căutării din Start.
## 1d. Runda a patra: Background Apps și notificări

- **Background Apps deschide fereastra originală a aplicației.** Înainte, NotchMonard făcea vizibile cu forța ferestre ascunse ale aplicației: helper-ul Qt al Viber, fereastra WPF a Volumey (de aici fereastra albă). La Telegram focusa fereastra ascunsă de aplicația însăși (DWM-cloaked), deci nu se întâmpla nimic. Acum:
  1. dacă aplicația are o fereastră reală vizibilă sau minimizată (cu titlu, nu e cloaked, nu e dialog), o aduce în față;
  2. altfel, repornește aplicația, cum face Start-ul: aplicațiile cu o singură instanță (Telegram, Viber, Discord, Steam) își arată singure fereastra. Aplicațiile din Store (Volumey) sunt pornite prin AppUserModelID;
  3. panoul se închide după ce ai ales o aplicație.
  - Verificat: Viber, Volumey, Telegram (din tray) și Process Lasso se deschid cu interfața lor.
  - Același mecanism e folosit și la click pe o notificare de la o aplicație din tray.
- **Notificări fluide.** Înălțimea fiecărui card era măsurată din nou cu DirectWrite la fiecare cadru (50 de card-uri), iar scroll-ul sărea câte 44 px. Acum măsurătorile textului sunt păstrate în cache (valabil pentru toate listele), iar scroll-ul e proporțional și animat, ca în Clipboard.
## 2. Probleme găsite, încă nereparate

- ~~**`WM_MOUSEHWHEEL` nu e tratat nicăieri.** Scroll-ul orizontal de pe touchpad nu face nimic.~~ ✅ *(tratat în Island, Taskbar, Start Menu și Settings)*
- ~~**Cod mort.** În Island, `ToggleKeepAwake`, `LockScreen` și `EmptyRecycleBin` au handler, dar nu sunt desenate nicăieri. În Settings, la fel `ToolKeepAwake`.~~ ✅ *(toate conectate vizibil în tab-ul Tools și Settings → Tools)*
- ~~**`gpu_percent` și `fps_estimate` nu sunt măsurate niciodată**, deci afișează mereu 0. Trebuie fie implementate (PDH `\GPU Engine(*)\Utilization Percentage`), fie ascunse.~~ ✅ *(`gpu_percent` măsurat real prin Windows PDH `\GPU Engine(*engtype_3D*)\Utilization Percentage`; cipul `FPS` este ascuns când nu există măsurătoare reală)*
- ~~**Start menu-ul nu e DPI-aware.** Scalează după înălțimea monitorului / 1080 și nu tratează `WM_DPICHANGED`.~~ ✅ *(scaling pe DPI real per monitor + `WM_DPICHANGED`)*
- **Fișierele `.bak_*` din `src/`.** Pot fi șterse după ce confirmi că modificările sunt bune. *(păstrate local; ignorate în `.gitignore`)*

## 3. Idei noi: Island / Notch

1. **Live Activities în notch-ul strâns**, ca pe iPhone:
   - ~~progresul download-urilor;~~ ✅
   - ~~timer/pomodoro;~~ ✅
   - ~~„meeting în 5 min” din calendar;~~ ✅ *(`services/calendar.rs`: WinRT `AppointmentStore` + `*.ics`)*
   - ~~încărcarea bateriei la conectare;~~ ✅
   - ~~schimbarea rețelei („Conectat la ArcherC6”).~~ ✅ *(tranziții Wi-Fi / Ethernet / Internet în `services/network.rs`)*
2. **Clipboard Pro**:
   - ~~căutare în istoric;~~ ✅ *(bară de căutare live în header)*
   - ~~ștergere per element (click dreapta);~~ ✅
   - ~~„Paste as plain text”;~~ ✅
   - ~~OCR pe imagini (`Windows.Media.Ocr`, local): copiezi un screenshot și primești textul;~~ ✅
   - ~~detectare automată de link / culoare / email cu acțiuni rapide.~~ ✅ *(+ JSON, Base64, URL-encoded, Unix timestamp, path flip)*
3. ~~**Curățarea orbitei.** Settings, Mute Mic și Color Picker apar de 2–3 ori. Pot fi înlocuite cu:~~ ✅
   - ~~**Focus / Do Not Disturb**: oprește toast-urile și pune statusul;~~ ✅ *(toggle în Tools + icon DND subtil în notch)*
   - ~~**Screen recorder**: `Win+Alt+R` / Snipping Tool video;~~ ✅
   - ~~**Hotspot mobil** (on/off).~~ ✅
4. ~~**Drop zone pe notch.** Tragi un fișier pe notch: se deschide shelf-ul, cu opțiunile „Trimite pe telefon” / „Copiază calea” / „Arhivează”.~~ ✅ *(butoane rapide per fișier în shelf: QR Share, Copy path, Zip `.zip`)*

## 4. Idei noi: Taskbar

1. ~~**Grupare cu badge.** Brave cu 3 ferestre devine o singură iconiță cu „3”. La hover apare lista ferestrelor, cu preview (thumbnail-ul există deja).~~ ✅ *(grupare cu badge + ciclu ferestre la click implementate; preview thumbnail existent)*
2. ~~**Reordonare prin drag** a aplicațiilor pinned. Ordinea stabilă e acum baza pentru asta.~~ ✅ *(drag orizontal/vertical cu indicator vizual și salvare în `config.json`)*
3. ~~**Baterie în zona din dreapta** pe laptopuri (`has_battery`). Procent + încărcare; click deschide Power plan (care există deja în Controls).~~ ✅ *(click deschide `ms-settings:batterysaver`)*
4. ~~**Meniu click dreapta pe rețea**:~~ ✅
   - ~~conectare VPN (`vpn.rs` există);~~ ✅
   - ~~viteza curentă ↓/↑ (`net_down_kbps` există);~~ ✅
   - ~~copiere IP local.~~ ✅
5. ~~**Pill-uri pentru desktopurile virtuale** (1 · 2 · 3) lângă Start.~~ ✅ *(`services/virtual_desktop.rs` via registry + `Ctrl+Win+Left/Right`)*
6. ~~**Ceas cu calendar.** Click arată luna curentă plus evenimentele de azi (WinRT `AppointmentStore`, local).~~ ✅ *(popup interactiv per monitor cu navigare luni și evenimentele zilei selectate)*

## 5. Idei noi: Start

1. ~~**Căutare inteligentă**:~~ ✅
   - ~~`=12*7` → calculator;~~ ✅
   - ~~`100 usd in mdl` → conversie;~~ ✅ *(`services/currency.rs` cu rate offline + refresh zilnic)*
   - ~~`>` → comandă în terminal;~~ ✅
   - ~~`?` → căutare web.~~ ✅
   - ~~`::` → Snippet / Prompt Vault.~~ ✅ *(`services/snippets.rs`)*
2. ~~**Căutare de fișiere** prin indexul Windows Search (`SystemIndex`), cu rezultate grupate pe Aplicații / Fișiere / Setări.~~ ✅ *(implementat prin indexer propriu rapid `start_menu/files.rs`)*
3. ~~**Deep-link-uri în Setări Windows.** Scrii „bluetooth”, „display”, „sunet” și se deschide direct pagina `ms-settings:` potrivită.~~ ✅
4. ~~**Navigare completă din tastatură pe ecranul home**: săgeți prin plăci și recente, Tab între secțiuni.~~ ✅ *(`Tab`/`Shift+Tab` + săgeți pe 4 secțiuni + focus ring accent)*
5. ~~**„Continuă de unde ai rămas”**: ultimele 2–3 foldere deschise în Explorer și ultimele tab-uri din browser (via Jump Lists).~~ ✅ *(`win32/jumplist.rs`: `recent_resume_items()` cached 30s)*

## 6. Pași următori recomandați

1. Testează versiunea nouă (vezi mai jos), în special AnyDesk maximizat și scroll-ul pe touchpad în Clipboard.
2. ~~Aplică scroll-ul proporțional și în celelalte liste (secțiunea 2, primul punct).~~ ✅
3. ~~Implementează gruparea cu badge + hover list (secțiunea 4.1) și ștergerea per element din Clipboard.~~ ✅

Build nou: `target\next\release\Win11Notch.exe`. Instanța care rulează acum blochează `target\release`.

## 7. Planuri de implementare (Roadmap)

1. ~~**Migrare Layout Engine pe `taffy` (Flexbox / CSS Grid peste Direct2D):**~~ ✅ *(12/12 tab-uri Island migrate; opțional rămân Settings / Taskbar / Start)*
   - ~~Integrarea crate-ului Rust pur `taffy` (0 runtime, sub 1 MB) ca motor de layout declarativ tip CSS Flexbox/Grid peste randarea nativă Direct2D la 240Hz și ~20 MB RAM.~~ ✅
   - ~~Migrare incrementală per tab/componentă fără regresie vizuală sau funcțională, eliminând calculele manuale de pixeli (`x, y, w, h`).~~ ✅
2. **Target `v1.0.1` — Visual „macOS / Glass” real (DirectComposition + Windows 11 Blur + Direct2D Shaders):**
   - DirectComposition + `DwmSetWindowAttribute` / Acrylic blur real de Windows 11 combinat cu efecte/shadere Direct2D (`D2D1_EFFECT_GAUSSIAN_BLUR`).
   - Aspect autentic de tip CSS `backdrop-filter` nativ pe GPU, cu consum infim de RAM/GPU și fără overhead-ul WebView2/Electron.

## 8. Funcționalități noi contemporane (implementate dec. 2026)

1. ~~**AI Agents Vibecoder Suite (`services/git_context.rs`, `ui/island/tabs_secondary.rs`):**~~ ✅
   - cheie multi-workspace `(source, workspace_hint)` pentru instanțe paralele ale aceluiași agent;
   - badge live **Git branch + fișiere modificate** (`main · 3` / `main ✓`);
   - acțiuni directe pe card: **Copy Context**, **Terminal**, **Editor** și **Clear done**.
2. ~~**Local Dev Ports Radar (`services/system_monitor.rs`, `ui/island/tabs_secondary.rs`):**~~ ✅
   - evidențiere automată pentru porturile de dev (`3000`, `5173`, `8000`, `8080`, etc.) cu badge `DEV`;
   - **Open `http://localhost:<port>`** + **Kill PID** (cu protecție pentru `node.exe` și procese critice).
3. ~~**Snippet / Prompt Vault (`services/snippets.rs`, Island `Notes | Snippets`, Start `::`):**~~ ✅
   - stocare persistentă `%APPDATA%\NotchMonard\snippets.json`, căutare rapidă `::` în Start și **+ From Clip** / copy / delete în Island.
4. ~~**Window Snap Layouts Bar (`services/window_snap.rs`, Island `Tools`):**~~ ✅
   - aranjare rapidă a ferestrei active (`Left`, `Right`, `Center`, `Max`, `Next ↦`) strict pe `work_rect`-ul monitorului unde se află notch-ul.
5. ~~**Clipboard Smart Developer Transforms (`services/clipboard_smart.rs`, Island `Clipboard`):**~~ ✅
   - detecție automată și transformări rapide pentru `URL`, `Email`, `Hex Color` (RGB/HSL), `JSON` (Pretty/Minify), `Base64` (Decode), `URL-encoded`, `Unix timestamp` → dată și `File path` (`\` ↔ `/`).
6. ~~**20-20-20 Eye-Care & Daily Focus Stats (`services/timer.rs`, Island `Timer` + Live Activity):**~~ ✅
   - reminder subtil de odihnă a ochilor (oprit automat în joc fullscreen sau DND) + contor zilnic persistent de sesiuni și minute Pomodoro (`focus_stats.json`).
