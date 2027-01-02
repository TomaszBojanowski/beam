# Beam — plan

Natywna aplikacja GNOME (Rust, GTK4, libadwaita) zgodna z protokołem LocalSend v2.
App ID: `me.bojanowski.Beam`.

Jedyne źródło prawdy o protokole: <https://github.com/localsend/protocol> (README, v2).

## Etapy

- **Etap 1:** szkielet + wykrywanie urządzeń (lista urządzeń w oknie)
- **Etap 2:** odbieranie (serwer HTTPS z certyfikatem self-signed, okno akceptacji,
  zapis do `~/Pobrane`, odbiór tekstu)
- **Etap 3:** wysyłanie (pliki, przeciąganie, tekst, postęp, anulowanie)
- **Etap 4:** ustawienia (nazwa urządzenia, folder), działanie w tle, powiadomienia
  systemowe, wskazówka o firewallu (port 53317)
- **Foldery (przed etapem 5):** wysyłanie i odbieranie z podkatalogami, sprawdzanie rozmiaru
  odebranych plików; wchodzi do 0.1.0
- **Etap 5:** Flatpak, tłumaczenia, metainfo, ikona

## Po 0.1.0 — plan wydań

Funkcje oficjalnej aplikacji LocalSend, których Beam jeszcze nie ma. Każde wydanie najpierw
projektujemy w całości (wygląd według „Zasad wyglądu”, wzór: Warp), potem wdrażamy krok po kroku.

### Wydanie 0.2

Testy i odporność (pakiet 5 z audytu z 2026-12-20), zrobione 2026-12-20:

- **Testy sieci** (`src/server/tests.rs`): serwer i klient Beam rozmawiają ze sobą przez pętlę
  zwrotną, na portach od systemu: dobry plik, zły certyfikat po obu stronach, za krótki plik, zły
  i powtórzony token, anulowanie przez nadawcę i przez odbiorcę. Wykryły, że plik, który skurczył się
  w trakcie wysyłania, wstrzymywał wysyłanie na 30 s (poprawione).
- **Niepełny plik** jest zapisywany jako „film.mov.part”, a nazwę dostaje po sprawdzeniu, w jednym
  kroku i bez nadpisywania (`renameat2` z `RENAME_NOREPLACE`).
- **Uszkodzony certyfikat** nie zatrzymuje Beam: każdy plik jest zapisywany w jednym kroku,
  nieczytelny albo niepasujący do klucza zastępuje nowy, a gdy nowego nie da się zapisać, okno mówi
  o tym na pasku u góry.
- **Nazwy plików z urządzeń Apple** są ujednolicane do NFC („ę” jako jeden znak).
- **Cairo zamiast Vulkana (audyt nr 17).** Ręczna próba Tomasza z `GSK_RENDERER=cairo` (2026-12-20):
  wygląd poprawny i płynnie (przełączanie Wyślij/Odbierz, Preferencje, wysyłanie pliku na telefon).
  Pomiar `build-aux/pomiar-lekkosci.py`, wydawniczy Flatpak w izolowanej sesji, 2 przebiegi, PSS:
  okno otwarte 126 MiB z Vulkanem i 51 MiB z Cairo, po zamknięciu okna 89 i 49 MiB, start w tle 41
  i 41 MiB. Cairo jest więc w obu manifestach (`--env=GSK_RENDERER=cairo`; inny renderer: `flatpak
  override --user --device=dri --env=GSK_RENDERER=vulkan me.bojanowski.Beam`).

Nowe funkcje, zrobione 2026-12-21:

- **Wysyłanie do urządzenia wymagającego PIN-u:** okienko z polem na PIN (znaki ukryte, Enter
  wysyła), po złym PIN-ie „Nieprawidłowy kod PIN” i następna próba, Anuluj wraca do listy urządzeń.
  Oficjalny serwer liczy złe próby i odpowiada 429 na czwartą prośbę: wtedy „Zbyt wiele prób”.
  Sprawdzone z biblioteką LocalSend 1.19.1, która wymaga PIN-u.
- **Oryginalne daty plików przy odbiorze.** Od wersji 2.1 protokołu każdy plik w `prepare-upload`
  może mieć `metadata.modified` i `metadata.accessed` (oba nieobowiązkowe, w RFC 3339; oficjalna
  aplikacja pisze je z nanosekundami). Odebrany plik dostaje je, zanim zniknie „.part”; data, której
  nie da się odczytać, jest pomijana. LocalSend na iOS nie podaje dat zdjęć z galerii (data zdjęcia
  zostaje w EXIF), więc te dostają dzisiejszą. Beam też wysyła daty swoich plików, także w
  folderach, tak jak oficjalna aplikacja: w UTC, do nanosekundy; biblioteka LocalSend 1.19.1
  zapisuje je co do nanosekundy (sprawdzone w izolowanej sesji).
- **Pomiar przy wydaniu** (`build-aux/porownanie-pamieci.sh --beam-from`, 2026-12-21): Beam 0.2.0
  i LocalSend 1.19.1, każda aplikacja sama, 2 przebiegi po 5 minut, PSS. W tle: Beam 40,7 i 40,6 MiB,
  0 wybudzeń, 6 wątków; LocalSend 175,1 i 174,7 MiB, 14 i 14 wybudzeń, 64 wątki. Z oknem: Beam 49,8
  i 49,7 MiB, LocalSend 184,1 i 185,2 MiB. Wobec 0.1.1 w tle tyle samo (na przemian, w tych samych
  warunkach: 0.1.1 41,7–41,8 MiB, 0.2.0 41,7–42,0 MiB). Na stronie i w README: 41 i 175 MiB w tle,
  50 i 185 MiB z oknem, „4 razy lżejszy”.

### Wydanie 0.3

Zrobione 2026-12-21 i 2026-12-22, każdy punkt z testem w izolowanej sesji:

- **Ulubione urządzenia:** gwiazdka na liście urządzeń, na stronie „… chce wysłać …” i w grupie
  „Ulubione” w Preferencjach. Zapamiętane po odcisku certyfikatu; nazwa jest tylko do wyświetlania.
- **Przyjmowanie bez pytania** (szybki zapis): Nigdy / Od ulubionych / Od wszystkich, domyślnie Nigdy.
- **Historia odebranych plików** na karcie Odbierz: jeden wpis na przesyłkę, najwyżej 100,
  `history.json` w katalogu danych.
- **Domyślna nazwa urządzenia:** kolejność Preferencje → ładna nazwa → nazwa hosta sprawdzona
  z podstawioną usługą `hostname1`, także w Flatpaku. Nazwa jest pobierana raz.
- **„Otwórz za pomocą → Beam” w Plikach:** `MimeType=application/octet-stream`, `%U`, w Flatpaku przez
  portal dokumentów, bez dodatkowych uprawnień. Beam nie staje się domyślną aplikacją.
- **Odebrany tekst:** GNOME na Waylandzie pozwala zmienić schowek tylko oknu z fokusem (sprawdzone),
  więc tekst trafia do schowka od razu tylko wtedy, gdy okno jest aktywne. W innym razie powiadomienie
  ma przycisk „Kopiuj”. Sam link (http lub https) ma też przycisk „Otwórz”.
- **Powiadomienie o odebranym zdjęciu:** miniatura z `glycin-thumbnailer` (osobny proces, także HEIC),
  przycięta do kwadratu, bo tylko takie ikony przyjmuje portal, i „Pokaż w folderze”.
- **„Spróbuj ponownie”** po nieudanym wysłaniu i **nazwa pliku w prośbie**, gdy jest tylko jeden.
- **Porządki w kodzie:** nr 3, 4 i 6 z audytu.
- **Bez `ashpd`:** pominięte w 0.3 (decyzja Tomasza z 2026-12-22): 0,8 MB pliku, bez wpływu na pamięć.
- **Pomiar przy wydaniu** (`build-aux/porownanie-pamieci.sh --beam-from`, 2026-12-22): Beam 0.3.0
  i LocalSend 1.19.1, każda aplikacja sama, 2 przebiegi po 5 minut, PSS. W tle: Beam 40,5 i 40,8 MiB,
  0 wybudzeń, 6 wątków; LocalSend 174,4 i 175,7 MiB, 13 i 13 wybudzeń, 64 wątki. Z oknem: Beam 49,6
  i 49,3 MiB, LocalSend 184,5 i 183,9 MiB. Na stronie i w README: 41 i 175 MiB w tle, 49 i 184 MiB
  z oknem, „4 razy lżejszy”.

### Wydanie 0.3.1

Tylko dźwięki, bez czekania na resztę 0.4 (decyzja Tomasza z 2026-12-22):

- **Dźwięki powiadomień** (zrobione 2026-12-22, domyślnie wyłączone): inny przy prośbie, inny po odebraniu
  plików lub tekstu. Własne, jak kalimba, z `build-aux/sounds.py`. GNOME 51 pomija dźwięk powiadomienia
  z portalu, więc gra je `paplay` ze środowiska GNOME, w osobnym procesie, jako dźwięk systemowy
  (`media.role=event`). Milczą przy „Dźwięk alarmu: Brak” i słuchają suwaka „Dźwięki systemowe”. Trybu
  „Nie przeszkadzać” i ustawień powiadomień dla aplikacji Flatpak nie widzi. Uprawnienie
  `--socket=pulseaudio` (zatwierdzone 2026-12-22) obejmuje też mikrofon, bo osobnego do samego odtwarzania
  nie ma. Beam używa go tylko do odtwarzania i tak ma zostać; mówią o tym README i metainfo.
- **Pomiar przy wydaniu** (2026-12-22): 0.3.0 i 0.3.1 na przemian, 2 przebiegi po minucie, PSS. W tle: 0.3.0
  28,2 i 30,2 MiB, 0.3.1 29,8 i 30,2 MiB, 0 wybudzeń, 6 wątków; po 10 dźwiękach 29,0 MiB. Z oknem: 0.3.0 37,5
  i 39,0 MiB, 0.3.1 39,4 i 37,8 MiB. Czyli bez zmian. Obok działał drugi Beam, co zaniża PSS, więc na stronie
  i w README zostają liczby 0.3.0, zmierzone bez innych aplikacji Flatpak. Plik Flatpaka: 2,36 MB (0.3.0: 2,35).

### Wydanie 0.4

- **Ponowne uruchomienie po aktualizacji** (zrobione 2026-12-22): Beam w tle zauważa, że Flatpak go
  zaktualizował, i uruchamia się w nowej wersji, tylko przy zamkniętym oknie i gdy nic nie jest przesyłane.
  Czeka też na nieprzeczytany tekst, bo ten jest tylko w pamięci. (Po aktualizacji do 0.3.1 stara wersja
  działała w tle dalej, bez dźwięków.) Flatpak tworzy w starej kopii plik `/app/.updated`; Beam czeka na
  niego przez inotify (0 wybudzeń), a nową wersję uruchamia portal Flatpaka (`Spawn`), gdy stara odda nazwę
  na szynie i port. Przerwa w odbieraniu: około 0,2 s. Zadziała od aktualizacji następnej po 0.4.
- **Ulubione na górze listy urządzeń** (zrobione 2026-12-22): w kolejności oznaczania, potem pozostałe,
  w kolejności znalezienia. Oznaczone gwiazdką od razu idzie na górę.
- **Dodawanie urządzenia po adresie IP** (zrobione 2026-12-22), gdy wykrywanie zawodzi: „Wpisz adres IP” przy
  wyborze urządzenia, także z innym portem (`adres:port`). Beam pyta urządzenie o dane (`/info`), a potem
  łączy się jak zwykle, tylko z certyfikatem o podanym odcisku. Adres nie jest zapamiętywany.
- **Pomiar przy wydaniu** (2026-12-22), PSS, obok drugi Beam: w tle 0.3.1 27,7 MiB, 0.4.0 27,5 MiB, 0 wybudzeń,
  6 wątków; z oknem 34,0 i 33,7 MiB. Czyli bez zmian. Plik Flatpaka: 2,38 MB (0.3.1: 2,36).

### Wydanie 0.5

Po przeglądzie kodu (2026-12-22), zrobione:

- **Historia:** na starcie 20 ostatnich wpisów i „Pokaż wszystkie”, a nowy wpis jest dokładany, bez budowania
  listy od nowa. Przy 100 wpisach najdłuższa klatka po otwarciu okna: przed 55–60 ms, po 21–22 ms, a okno
  zajmuje 18 zamiast 22 MiB (PSS). W tle bez zmian: 0 wybudzeń, 6 wątków.
- **Nazwy folderów od nadawcy i nazwy urządzeń** są skracane i czyszczone tak jak nazwy plików, także w historii.
- **„Otwórz folder” i „Pokaż w folderze”** mówią, gdy pliku lub folderu już nie ma, także z powiadomienia.
- Na później, przy okazji zmian w tych plikach: podział `Receive::push`, krótsze akcje menu,
  wspólne przyciski z `ui/mod.rs` w osobnym pliku, wspólny odczyt i zapis JSON.

- **Wysyłanie do kilku urządzeń naraz** (2026-12-23, `src/ui/send_many.rs`): „Wybierz kilka” pod listą zamienia
  gwiazdki i strzałki na pola wyboru; bez tego kliknięcie urządzenia nadal od razu wysyła. Do wszystkich naraz,
  bez kolejki, żeby nikt nie czekał na cudzą zgodę. Każde urządzenie ma swój wiersz ze stanem, paskiem
  i anulowaniem, bez wspólnego paska. Błąd, odmowa i anulowanie dotyczą tylko jednego wiersza, a „Spróbuj
  ponownie” wysyła tylko do nieudanych. O PIN-y Beam pyta po kolei. Powiadomienie jest jedno, na końcu.
  Pomiar z oknem, 3 pliki po 6 MB, wersja spoza Flatpaka: przy jednym urządzeniu 23,1 MiB (PSS), przy trzech
  26,4 MiB, klatki w trakcie wysyłania do 1,8 ms, najdłuższa ze wszystkich 19,9 ms; potem w tle 0 wybudzeń, 6 wątków.

- **Próba na iPhonie i iPadzie** (Tomasz): wybór kilku, wysyłanie do obu naraz i postęp każdego działają.

### Wydanie 0.6

- **Układ na wąskie i niskie okna** (2026-12-24, `src/ui/layout.rs`): każda strona jest w `AdwBreakpointBin`.
  W wąskim oknie (do 400 sp) ikony i odstępy są mniejsze, a strony z listą nie mają ikony; w niskim (do 400 sp)
  nie ma jej żadna. W małym oknie podpis urządzenia to model i adres, a pasek postępu jest krótszy (`GtkLevelBar`,
  bo `GtkProgressBar` ma w stylu libadwaita co najmniej 150 px). Przyciski jeden pod drugim mają główny na górze.
  W niskim i szerokim oknie (od 420 sp) strona startowa ma mniejsze odstępy, a lista urządzeń jest obok tytułu
  i przycisków (`AdwMultiLayoutView`), więc przy 640×330 mieszczą się bez przewijania, także z dużym tekstem.
  Okno 460×600 wygląda jak w 0.5.0. Sprawdzone w 360×640, 360×800 i 640×330, po polsku i angielsku,
  także z tekstem powiększonym 1,5 raza. Nie sprawdzone na telefonie z Linuksem.

### Wydanie 0.6.1

- **Luka RUSTSEC-2026-0724 w zbus** (poprawione 2026-12-27): zbus 6.8.0, używany przez `ashpd`,
  można było odciąć od D-Bus wiadomością z nieznanym polem nagłówka. Teraz jest 6.9.0, bez innych zmian
  w zależnościach. Sprawdzone we Flatpaku w izolowanej sesji: działanie w tle, autostart, wybór pliku, powiadomienia.
- **Luka RUSTSEC-2023-0071 w rsa 0.9.10** dotyczy tylko `build-aux/peer`, narzędzia do pomiarów z osobnym
  `Cargo.lock`. Nie trafia ono do paczki, więc zostaje bez zmian.

### Wydanie 0.6.2

- **Pamięć** (2026-12-27): zamknięte okno zwalnia swoje układy. Wzrost na otwarcie okna: 0,37 → 0,04 MiB, na odbiór
  w tle: 0,31 → 0,04 MiB. Reszta zostaje w libadwaita 1.10.0. Pilnuje tego `build-aux/pomiar-wzrostu.py`.
- **Najwyżej 20 nieprzeczytanych tekstów** (2026-12-27): następny dostaje odmowę 429, dopóki któryś nie zostanie
  przeczytany.
- **Anulowanie wysyłania** (2026-12-28): okno nie czeka, aż system uzna połączenie za zerwane (do 30 s). Urządzenie
  dowiaduje się o anulowaniu w tle, najwyżej przez 5 s. Gdy zniknęło w trakcie pliku, okno wraca po 0,6 s zamiast 28 s.

### Wydanie 0.6.3

- **Test z oficjalnym LocalSend 1.19.1** (2026-12-28) wykazał trzy błędy, wszystkie poprawione: Beam obcinał spacje
  na początku i końcu nazw, nie mówił o wyłączonym szyfrowaniu i po zbyt wielu błędnych PIN-ach radził poczekać,
  a LocalSend liczy je aż do ponownego uruchomienia.
- **Kod 429** oznacza w LocalSend tylko zbyt wiele błędnych PIN-ów, a w Beamie tylko 20 nieprzeczytanych tekstów.
  Rada zależy więc od tego, co było wysyłane.
- **Wysyłanie do kilku urządzeń** nie ma dużej ikony, także na ekranie wyniku, więc przy trzech urządzeniach
  mieści się w oknie 460×600.
- **Anulowanie odbierania** nie czeka na nadawcę, który zniknął: okno wraca po 0,9 s zamiast 5,3 s. Beam mówi mu
  o anulowaniu przez najwyżej 0,5 s, a potem już w tle.
- **Na później, rzadkie:** gdy nadawca urwie się w chwili błędu zapisu, Beam może pokazywać „Receiving…” do 60 s.

### Wydanie 0.6.4

- **Błąd zapisu a nadawca** (2026-12-29): gdy pliku nie dało się zapisać, np. z braku miejsca, Beam zamykał połączenie,
  zanim nadawca przeczytał odpowiedź 500. Beam jako nadawca pokazywał wtedy czasem „Połączenie z urządzeniem zostało
  przerwane” i pomijał następne pliki. Teraz odbiorca czyta resztę pliku jeszcze przez najwyżej 5 s.
- **Błąd przy zamykaniu pliku** (2026-12-29): dysk, który zgłasza brak miejsca dopiero przy zamykaniu (mogą tak działać
  dyski sieciowe), dawał „Odebrano” dla niezapisanego pliku. Odtworzone tylko na sztucznym dysku FUSE. `fsync` nie jest
  potrzebny: ext4 i Btrfs w próbach odmawiały już przy zapisie.
- **Teksty** (2026-12-29): kod 500 w trakcie przesyłania pliku mówi, że urządzenie nie mogło zapisać plików, a pomoc
  wymienia też zgodę na Androidzie.

### Wydanie 0.6.5

- **Luka GHSA-v9rf-3vmw-55xv w zbus** (poprawione 2026-12-29): zbus 6.9.0, używany przez `ashpd`, można było odciąć
  od D-Bus albo obciążyć pamięć jedną nietypową wiadomością. Teraz jest 6.11.0, bez innych zmian w zależnościach.

### Wydanie 0.6.6

- **Luka GHSA-jpqc-cvpm-8cx4 w zbus** (poprawione 2027-01-01): program, który wystawia usługę D-Bus przez zbus, mógł
  przestać odpowiadać. Beam żadnej takiej usługi nie wystawia, więc go to nie dotyczyło. Jest 6.12.0 zamiast 6.11.0.
- **Zamykanie w trakcie odbioru** (poprawione 2026-12-31): od 0.6.4 nadawca, który po anulowaniu dalej wysyłał plik,
  opóźniał zamknięcie Beama o 5 s. Teraz trwa to 0,05 s. Oficjalny LocalSend przerywa od razu, więc z nim nie było
  tego opóźnienia.
- **Lista „Aplikacje w tle”** (2027-01-01): zamknięty Beam zostawał na niej, bo portal nie zauważa końca programu bez
  okna (flatpak/xdg-desktop-portal#2164). Teraz Beam przy zamykaniu bez okna uruchamia przez portal Flatpaka pusty
  proces (`background::leave_list`) i znika z listy po około 5 s. Obejście trzeba usunąć, gdy portal poprawi #2164.

### Wydanie 0.6.7

- **Brak dostępu do folderu zapisu** (poprawione 2027-01-02): gdy Beam nie miał dostępu do folderu, na przykład po
  wyłączeniu go we Flatsealu, zapisywał pliki w pustym folderze wewnątrz piaskownicy i mówił „Odebrano”, a pliki
  znikały z zamknięciem programu. Teraz przed pytaniem o zgodę sprawdza, gdzie folder leży (`files::can_save`), nie
  przyjmuje plików, odpowiada nadawcy kodem 500 i pokazuje „Nie można zapisać plików” z przyciskiem „Preferencje”.
  To samo dotyczy folderu tylko do odczytu i takiego, którego nie ma na komputerze. Teksty dochodzą dalej.
- **Bez uprawnienia `dri`** (2027-01-02): Cairo nie używa karty graficznej. Okno, wysyłanie, odbieranie i miniatury
  działają bez niego w Waylandzie i w X11.

### Wydanie 0.6.8

- **Pamięć przy wielu prośbach** (2027-01-02): każde utworzone i zamknięte okno zostawia ok. 30 KiB, bo `AdwBreakpointBin`
  w libadwaita 1.9.0–1.9.4 i 1.10.0 nie zwalnia swoich `AdwBreakpoint`. Ktoś w tej samej sieci mógł więc prośbami zwiększać
  pamięć Beama działającego w tle o 0,3–0,5 GB na minutę. Teraz okno znika dopiero 5 s po ostatniej prośbie
  (`Ui::release_window_later`), więc wszystkie dzielą jedno. Pilnuje tego `build-aux/pomiar-wzrostu.py`.
  Gdy Beam nie ma dostępu do folderu, komunikat o tym pokazuje najwyżej raz na sekundę, bo jego strona też zostawia 2,5 KiB.
  Po 30 s próśb w tle 0.6.7 ma 151–156 MiB własnej pamięci, a 0.6.8 8–10 MiB (Flatpak, także bez dostępu do folderu).
  Przy otwartym oknie obie zatrzymują się na ok. 13 MiB. Rzadsze prośby dalej mają osobne okna: 100 próśb co 6 s to
  4 MiB w obu wersjach, a 200 otwarć okna 9 MiB. To zniknie dopiero z poprawioną libadwaita.
- **Poprawka w libadwaita** to `f2e30ed1` na gałęzi głównej i `ade7df25` w `libadwaita-1-10`, obie z 2026-10-20. Nie ma jej
  jeszcze żadne wydanie (ostatnie to 1.10.0). Na próbie z nią Beam 0.6.7 zostawia 0,5 KiB na prośbę, a na całej gałęzi 1.10
  nic (jest tam też poprawka `AdwViewStack`, `26d00ac5`), także przy zwykłym otwieraniu okna.
- **Pomoc, adres IP i PIN** (2027-01-02): każde otwarcie zostawiało 210–440 KiB, bo `choose_future` z libadwaita-rs 0.9.2
  gubi referencję do okna dialogowego. Zamiast niej jest `ui::choose`.
- **Zamykanie w trakcie odbioru:** po prośbie, na którą nikt nie odpowiedział, Beam zamykał się w trakcie następnego odbioru
  przyjętego bez pytania, nie pytając o przerwanie, a plik przepadał. Znalazł to przegląd kodu.
- **Plik, którego nie da się doczytać przy wysyłaniu** (np. z wyjętego pendrive'a), nie udaje już zerwanego połączenia i nie
  zatrzymuje pozostałych. Plik, który w trakcie się skrócił, nadal wygląda jak zerwane połączenie (rzadkie, zostaje).
- **Limity dla innych urządzeń:** treść prośby musi przyjść w 60 s, a przedstawienie się urządzenia ma najwyżej 64 KiB, jak
  w LocalSend. Bez tego ktoś w tej samej sieci mógł zająć dużo pamięci bez niczyjej zgody.
- **Bardzo długie nazwy podfolderów** są skracane tak jak nazwy plików, zamiast kończyć się błędem zapisu.
- **Folder Pobrane, którego nie ma,** ma w komunikacie i w Preferencjach swoją nazwę zamiast `~`.
- **Jeden niezapisany plik** ma w komunikatach liczbę pojedynczą, także gdy nie zapisało go drugie urządzenie.
- **Twarde spacje** po jednoliterowych słowach w polskich tekstach; pilnuje ich `tests/translations.sh`.
- **Miniatura w powiadomieniu na X11** działa (sprawdzone, bez zmian w kodzie).
- **Pomiar przy wydaniu** (2027-01-02, `build-aux/porownanie-pamieci.sh`): Beam 0.6.8 i LocalSend 1.19.1, każda aplikacja
  sama, 2 przebiegi po 5 minut, PSS. W tle: Beam 41,0 i 40,5 MiB, 0 wybudzeń, 6 wątków; LocalSend 176,1 i 175,9 MiB, 15 i 14
  wybudzeń, 64 i 65 wątków. Z oknem: Beam 50,3 i 50,4 MiB, 1 i 1 wybudzenie; LocalSend 186,2 i 182,9 MiB, 14 i 15.
  Po zamknięciu okna: Beam 49,2 i 49,2 MiB, 0 wybudzeń; LocalSend 184,7 i 185,1 MiB, 14 i 13. Obie aplikacje miały własną
  kopię środowiska, bo obok działał zainstalowany Beam, a wspólna pamięć zaniża PSS. Na stronie i w README: 41 i 176 MiB
  w tle, 50 i 185 MiB z oknem, 49 i 185 MiB po zamknięciu, 0 i 14 wybudzeń, „4 razy lżejszy”.

### Na później

- **Przy każdej nowej wersji GNOME** sprawdzić, czy jej libadwaita ma `ade7df25` (powinna być w 1.10.1). Wtedy można usunąć
  `release_window_later` i zmniejszyć w `pomiar-wzrostu.py` limit na otwarcie okna. Odłożona próba jednego okna na cały czas
  działania jest w `notatki/jedno-okno.patch`; z poprawioną biblioteką jest niepotrzebna.
- **Przy nowej wersji libadwaita-rs** sprawdzić `AlertDialogExtManual::choose`. Gdy przestanie gubić referencję, `ui::choose`
  można zastąpić przez `choose_future`.

### Dystrybucja (po ustabilizowaniu 0.2)

- **Pakiet Flatpak dla ARM (aarch64):** repozytorium ma Beam tylko dla x86_64, a telefony z Linuksem mają zwykle
  ARM. Do tego czasu strona i README nie wspominają o telefonach z Linuksem.
- Sprawdzić wymagania GNOME Circle. Bez zgłaszania.

### Przed Flathubem (sprawdzone 2027-01-01, zgłoszenie odłożone)

- Wiek projektu i użytkownicy.
- HTTPS na bojanowski.me.
- Manifest napisany przez Tomasza.
- Decyzja o `--socket=pulseaudio`.
- Budowa na ARM.
- Próba na KDE.

### Może kiedyś (bez obietnic)

- Wymaganie PIN-u przy odbiorze w Beam.
- Udostępnianie przez link (pobieranie w przeglądarce bez LocalSend).
- Integracja z Nautilusem.

### Świadomie NIE robimy

- Wyłączania szyfrowania i trybu HTTP: urządzenia bez szyfrowania nie są weryfikowalne.
- Zmiany portu.
- Ikony w zasobniku: w GNOME jej rolę pełni działanie w tle.

## Zasady

- **Wydania** (od 2027-01-02): drobne poprawki zbieramy i wydajemy razem, najwyżej raz na kilka tygodni. Od razu wydajemy
  tylko luki bezpieczeństwa, utratę plików i błędy, przez które program nie działa.
- Nie używamy nazwy „LocalSend” w nazwie aplikacji; w opisie „zgodne z protokołem LocalSend”.
- Beam ma być lekki dla systemu — działa w tle cały czas, więc w spoczynku nie budzi procesora bez
  potrzeby i trzyma mało pamięci.

## Zasady wyglądu

- Wzór: Warp. Z LocalSend bierzemy tylko protokół. GNOME HIG, tylko styl libadwaita, bez własnego CSS.
- Dwie karty w nagłówku (AdwViewSwitcher): „Wyślij” i „Odbierz”.
- Każdy krok to osobna, wyśrodkowana strona (AdwStatusPage) z dużymi przyciskami (styl pill),
  przejścia przez AdwNavigationView.
- Wyślij: start („Wyślij pliki”, „Przeciągnij pliki lub foldery tutaj albo wybierz je”, przyciski
  „Wybierz pliki”, „Wybierz folder” i „Wyślij tekst”; upuszczenie w dowolnym miejscu okna) → „Wybierz urządzenie” (lista
  urządzeń) → przesyłanie („Czekanie na akceptację…”, potem pasek postępu, „Anuluj”) → koniec
  („Wysłano”, „Gotowe”). Kilka urządzeń: „Wybierz kilka” → „Wyślij do N urządzeń” → jedna strona z listą
  urządzeń, na której jest i przesyłanie („Anuluj wszystko”), i koniec („Wysłano do N z M urządzeń”).
- Odbierz: spoczynek („Gotowy do odbioru”, „Widoczny jako »<nazwa>«”) → prośba („<urządzenie> chce
  wysłać N plików (rozmiar)” albo „…N plików w folderze »nazwa«…”, „Odrzuć” / „Przyjmij”; aplikacja
  sama przełącza się na tę kartę) → postęp („Anuluj”) → koniec („Odebrano N plików”,
  „Przerwano przesyłanie” albo „Przerwano odbieranie”, a pod spodem ile plików doszło,
  „Otwórz folder”, „Gotowe”). Tekst: strona z tekstem,
  „Kopiuj” i „Gotowe”.
- Ustawienia (AdwPreferencesDialog) i „Zakończ” są w menu głównym w nagłówku.
- Powiadomienia systemowe tylko wtedy, gdy okno jest ukryte lub nieaktywne.

## Stan

Etapy 1–5 są gotowe. Wersja 0.1.0 jest opublikowana 2026-12-20: GitHub, flatpak.bojanowski.me
i beam.bojanowski.me. Wersja 0.1.1 (poprawki z audytu) jest opublikowana 2026-12-20, a wersja 0.2.0
2026-12-21, tak jak 0.2.1 (poprawki z drugiego audytu i data z NUL). Wersja 0.3.0 jest
opublikowana 2026-12-22, tak jak 0.3.1 (dźwięki powiadomień) i 0.4.0 (adres IP, ulubione na górze,
ponowne uruchomienie po aktualizacji) oraz 0.4.1 (krótsza historia i poprawki po przeglądzie kodu).
Wersja 0.5.0 (wysyłanie do kilku urządzeń naraz) jest opublikowana 2026-12-24.
Wersja 0.6.0 (układ na wąskie i niskie okna) jest opublikowana 2026-12-24.
Wersja 0.6.1 (poprawka bezpieczeństwa: zbus 6.9.0) jest opublikowana 2026-12-27.
Wersja 0.6.2 (mniej pamięci, limit tekstów, szybsze anulowanie) jest opublikowana 2026-12-28.
Wersja 0.6.3 (spacje w nazwach i czytelniejsze komunikaty) jest opublikowana 2026-12-29.
Wersja 0.6.4 (błędy zapisu odebranych plików) jest opublikowana 2026-12-29.
Wersja 0.6.5 (poprawka bezpieczeństwa: zbus 6.11.0) jest opublikowana 2026-12-29.
Wersja 0.6.6 (zbus 6.12.0 i zamykanie Beama) jest opublikowana 2027-01-01.
Wersja 0.6.7 (brak dostępu do folderu zapisu, bez uprawnienia `dri`) jest opublikowana 2027-01-02.
Wersja 0.6.8 (wycieki pamięci i poprawki z przeglądu kodu) jest opublikowana 2027-01-02.

### Wykrywanie i tożsamość urządzeń

- Urządzenie rozpoznajemy po odcisku: SHA-256 jego certyfikatu self-signed. Nasz certyfikat jest
  w `~/.config/beam/` (`cert.pem`, `key.pem`).
- Oficjalna aplikacja przedstawia certyfikat przy każdym połączeniu i wymaga go od innych. My też:
  bez certyfikatu nie ma połączenia, a przy niezgodnym odcisku `/register` jest pomijane,
  a `/prepare-upload` odrzucane (403).
- Na ogłoszenie odpowiadamy `POST /register`, sprawdzając przy tym certyfikat. Dopiero wtedy
  urządzenie trafia na listę. Gdy nie da się połączyć, odpowiadamy przez UDP.
- Urządzeń z wyłączonym szyfrowaniem (`http`) nie pokazujemy, bo nie da się ich sprawdzić.
- Ogłoszenie wysyłamy 3 razy (po 100, 500 i 2000 ms), jak oficjalna aplikacja: po starcie, po zmianie
  nazwy lub adresów komputera, przy wejściu na „Wybierz urządzenie” i po „Szukaj ponownie”.
- Słuchamy i ogłaszamy się we wszystkich sieciach IPv4 komputera naraz, także bez dostępu do
  Internetu. O zmianie adresów mówi jądro (netlink, `src/discovery/addresses.rs`), bez cyklicznego
  sprawdzania. `GNetworkMonitor` nie wystarczał: milczał po wyjęciu kabla, gdy działało Wi-Fi.
- Przy szukaniu i po zmianie adresów pytamy znane urządzenia przez `POST /register`. To, które dwa
  razy nie odpowie, znika z listy; tak samo to, z którym nie udało się połączyć.
- Po 10 s bez urządzeń „Wyszukiwanie urządzeń…” zmienia się w „Nie znaleziono urządzeń”: kręcące się
  kółko budziło procesor 7200 razy na minutę, a ta strona ani razu.

### Wysyłanie i odbieranie

Tam, gdzie specyfikacja milczy:

- Sam tekst to jeden plik `text/plain` z treścią w `preview`, do 16 KiB (jak w oficjalnej
  aplikacji). Odbiorca odpowiada 204. Dłuższy tekst idzie jako plik `.txt`.
- Na przeczytanie może czekać 20 tekstów. Następny dostaje 429, aż użytkownik któryś zamknie.
- Brak odpowiedzi użytkownika przez 60 s to odrzucenie (403).
- Gdy nadawca zamilknie na 30 s w trakcie pliku, plik przepada. Sesja bez przesyłania kończy się
  najpóźniej po minucie, żeby nie blokować innych.
- `POST /cancel` działa w obie strony: odbiorca też może nim przerwać wysyłanie. Gdy to my odbieramy,
  najpierw wysyłamy `/cancel`, a dopiero potem urywamy pliki. W odwrotnej kolejności nadawca
  pokazałby błąd zamiast „Anulowane przez odbiorcę”.
- Zamknięcie Beam w trakcie odbierania usuwa niepełne pliki.

### Foldery i niepełne pliki

- Specyfikacja nie wspomina o folderach. Jak w oficjalnej aplikacji: `fileName` to ścieżka
  z nazwą folderu na początku i `/` między katalogami („Wakacje/dzień 1/a.jpg”). Pustych katalogów
  nie da się tak przesłać.
- Przy wysyłaniu idziemy za dowiązaniami, tak jak oficjalna aplikacja.
- Przy odbieraniu ze ścieżki wypadają „..”, „.” i początek ścieżki bezwzględnej. Folder zawsze
  tworzymy nowy, a gdy nazwa jest zajęta (także przez dowiązanie), cały dostaje „ (1)”.
- Odebrany plik musi mieć dokładnie rozmiar z `prepare-upload` i zgodne `sha256`, jeśli nadawca je
  podał. Inaczej go usuwamy, razem z katalogami, które zostały puste. Tak samo po anulowaniu.
  Pliki odebrane wcześniej w całości zostają.
- Oficjalna aplikacja nie usuwa niepełnego pliku po anulowaniu (localsend/localsend#2493). Beam nie
  ma na to wpływu, bo protokół nie ma takiego polecenia.

### Lekkość

- Część sieciowa działa w jednym wątku. Nie ma żadnych cyklicznych liczników: ogłoszenia idą tylko
  po starcie (3 razy), po zmianie nazwy lub sieci i w odpowiedzi na innych.
- Przy działaniu w tle zamknięcie okna zwalnia je razem z widżetami, oprócz ok. 0,04 MiB, których nie
  zwalnia libadwaita 1.10.0 (naprawione w jej gałęzi 1.10). Zostaje też to, co musi przetrwać:
  znalezione urządzenia oraz teksty i wyniki, których użytkownik jeszcze nie zamknął. Okno powstaje
  od nowa przy otwarciu albo gdy przychodzi prośba o odbiór, a po prośbie znika po 5 s.
- Pliki płyną strumieniem, w obie strony. W pamięci są tylko bufory (do 512 KiB).
- Pomiar: `build-aux/pomiar-lekkosci.py [SEKUNDY] [PID]` na uruchomionym Beam (300 s domyślnie).
- Przed wydaniem także `build-aux/sesja.sh python3 -I "$PWD"/build-aux/pomiar-wzrostu.py PROGRAM` (pełna ścieżka): 1000 próśb
  w tle, najwyżej 0,005 MiB wzrostu na prośbę, i 40 otwarć okna, najwyżej 0,1 MiB na otwarcie.

Wersja wydawnicza, 2026-12-20, GNOME 51, spoczynek przez 5 minut w osobnej sesji bez innych urządzeń:

| Stan | CPU przed | CPU po | Wybudzenia przed | Wybudzenia po | PSS przed | PSS po |
| --- | --- | --- | --- | --- | --- | --- |
| Okno otwarte | 0,3 ms | 0,3 ms | 3 | 3 | 67 MiB | 69 MiB |
| W tle, po zamknięciu okna | 0,2 ms | 0,3 ms | 3 | 3 | 70 MiB | 30 MiB |
| W tle od logowania, bez okna | 0,0 ms | 0,0 ms | 0 | 0 | 13 MiB | 13 MiB |
| W tle, po odebraniu pliku 2 GB | — | — | — | — | 16 MiB | 14 MiB |

- Po zwolnieniu okna prosimy glibc o oddanie wolnej pamięci (`malloc_trim`). Bez tego zostaje 77 MiB,
  z tym 38 MiB (PSS, ten sam przebieg). Osobnego procesu do pracy w tle nie robimy.
- RSS (razem z bibliotekami wspólnymi z innymi programami): z oknem 138 MiB, po jego zamknięciu
  100 MiB (przed: 140), od logowania 44 MiB. Program zajmuje 6,1 MB (przed: 11,6 MB).
- Wątki: 6 w tle i 6 z otwartym oknem (z Cairo, 2026-12-27). Wszystkie śpią.
- Większość pamięci z oknem w tabeli to sterownik grafiki (Vulkan). Z Cairo okno dodaje ok. 12 MiB (RSS,
  2026-12-27).
- W prawdziwej sesji z otwartym oknem dochodzi do 50 wybudzeń na minutę (0,005% rdzenia): usługa
  dostępności GNOME odpytuje każdą aplikację z oknem.

#### Porównanie z oficjalną aplikacją

2026-12-20, Fedora 45, GNOME 51.2. Beam 0.1.0 (wydawniczy Flatpak) i LocalSend 1.19.1 (Flatpak
z Flathuba), oba w świeżej, prywatnej sesji GNOME z czystymi ustawieniami, bez innych urządzeń w sieci.
Skrypt `build-aux/pomiar-lekkosci.py`: CPU i wybudzenia przez 5 minut, pamięć (PSS) w osobnych
przebiegach, po jednej aplikacji naraz. Liczony jest sam proces aplikacji.

| Stan | | Beam | LocalSend |
| --- | --- | --- | --- |
| Start w tle, bez okna | pamięć (PSS) | 26 MiB | 158 MiB |
| | CPU / wybudzenia w 5 minut | 0,0 ms / 0 | 0,2 ms / 14 |
| | wątki | 6 | 66 |
| W tle, po zamknięciu okna | pamięć (PSS) | 54 MiB | 172 MiB |
| | CPU / wybudzenia w 5 minut | 0,2 ms / 2 | 0,2 ms / 14 |
| | wątki | 14 | 68 |
| Okno otwarte | pamięć (PSS) | 90 MiB | 168 MiB |
| | CPU / wybudzenia w 5 minut | 0,4 ms / 3 | 0,1 ms / 14 |
| | wątki | 15 | 70 |

- Procesora w spoczynku nie używa praktycznie żadna z nich. Różnica jest w pamięci.
- Beam 0.1.1 (wydawniczy Flatpak), ten sam pomiar startu w tle, bez okna (2026-12-20): 26,2 MiB PSS,
  0,0 ms CPU i 0 wybudzeń w 5 minut, 6 wątków; tyle samo co 0.1.0. Obok działała wtedy inna
  aplikacja na tym samym środowisku (niżej), więc PSS jest zaniżone, także w tabeli wyżej.
- **PSS zależy od innych aplikacji na tym samym środowisku Flatpaka** (2026-12-20): sam Beam w tle
  ma 41,6 MiB PSS, a obok drugiej aplikacji na GNOME 51 26,6 MiB, przy tym samym RSS (około 42 MiB).
  Pliki środowiska w testowej instalacji są wspólne z instalacją użytkownika, więc izolowana sesja
  tego nie wyklucza: liczby 26 MiB powyżej i na stronie są z chwili, gdy na komputerze działała taka
  aplikacja.
- **Porównanie na stronie** (`build-aux/porownanie-pamieci.sh`, 2026-12-21): Beam 0.1.1 i LocalSend
  1.19.1 z instalacji Flatpak, każda aplikacja sama w świeżej sesji GNOME, bez innych aplikacji
  Flatpak na komputerze, start w tle bez okna, 5 minut, 2 przebiegi. PSS: Beam 40,5 i 40,3 MiB,
  LocalSend 175,3 i 175,6 MiB; wybudzenia w 5 minut: Beam 0 i 0, LocalSend 13 i 14; wątki 6 i 63–64.
  Na stronie i w README: 40 i 175 MiB, „4 razy lżejszy”, wybudzenia 0 wobec 13–14.
- We Flatpaku PSS jest wyższe niż w tabeli wyżej, bo bibliotek środowiska GNOME z Flathuba nie dzieli
  z nikim, kto działa obok.

### Płynność

- **Jedno przejście naraz** (`src/ui/pages.rs`): nowa strona czeka, aż poprzednia skończy animację.
  Libadwaita zeruje animację przerwaną w połowie i strona skacze.
- **Strony przesyłania, prośby i wyniku wysyłania** powstają raz, potem zmienia się tylko ich treść.
  Miejsce na pasek postępu jest od początku, żeby nic się nie przesuwało.
- **Postęp** idzie do okna najwyżej 10 razy na sekundę (`src/pace.rs`), w obie strony.
- **Listę plików i ich typy** przygotowuje osobny wątek, zanim zacznie się przejście.
- **Pierwsze uruchomienie:** Cairo nie kompiluje programów sterownika grafiki, więc rozgrzewka (`warm_up.rs`)
  została usunięta (2026-12-22). Pomiar z Cairo bez niej, te same przejścia: najdłuższa klatka 21,4 ms przy
  pierwszym uruchomieniu, potem do 13,6 ms, żadne przejście nie jest ucięte. Wersja zbudowana ze źródeł, z rendererem
  GPU, może przyciąć przy pierwszych animacjach.
- **Pomiar:** `build-aux/pomiar-plynnosci.py`. Beam z `BEAM_FRAME_STATS=1` zapisuje czas każdej klatki
  do `beam-frame-stats.txt` w katalogu pamięci podręcznej, a skrypt sam przechodzi wysyłanie
  i odbieranie w prywatnym GNOME Shell (2560×1440, 120 Hz, skala 1,25). Drugim urządzeniem jest
  `build-aux/peer` na bibliotece LocalSend 1.19.1.

Wyniki z 2026-12-20: klatki dłuższe niż 16,7 ms / najdłuższa klatka. „Ucięte” to przejścia przerwane
w połowie. „Pierwsze” to pierwsze uruchomienie po instalacji, z pustą pamięcią podręczną sterownika.
Mierzona była wersja zbudowana lokalnie; we Flatpaku nie udało się przejść okna wyboru plików.

| Przejście | Przed | Po | Przed, `ngl` | Po, `ngl` |
| --- | --- | --- | --- | --- |
| start → urządzenia (pierwsze) | 4 / 74,9 ms | 0 / 16,5 ms | 7 / 108,1 ms | 0 / 16,6 ms |
| urządzenia → czekanie (pierwsze) | 3 / 99,9 ms | 0 / 8,8 ms | 3 / 133,5 ms | 0 / 8,6 ms |
| czekanie → wysłano (pierwsze) | 0 / 10,0 ms | 0 / 8,7 ms | 0 / 14,8 ms | 0 / 8,7 ms |
| wysłano → start (pierwsze) | 0 / 8,7 ms | 0 / 8,9 ms | 0 / 16,3 ms | 0 / 8,8 ms |
| start → urządzenia | 0 / 15,3 ms | 0 / 15,4 ms | 4 / 16,9 ms | 1 / 17,9 ms |
| urządzenia → czekanie | 0 / 8,8 ms / 2 ucięte | 0 / 9,9 ms | 0 / 14,5 ms / 2 ucięte | 0 / 8,8 ms |
| czekanie → wysłano | 1 / 16,8 ms | 0 / 16,5 ms | 1 / 22,2 ms | 1 / 27,7 ms |
| wysłano → start | 0 / 8,7 ms | 0 / 10,8 ms | 0 / 8,8 ms | 0 / 10,6 ms |
| Wyślij → prośba | 5 / 48,2 ms | 0 / 12,3 ms | 4 / 75,6 ms | 0 / 13,9 ms |
| prośba → odbieranie | 0 / 11,4 ms / 2 ucięte | 0 / 8,7 ms | 1 / 18,6 ms / 2 ucięte | 1 / 17,9 ms |
| odbieranie → odebrano | 1 / 23,2 ms | 0 / 11,5 ms | 5 / 26,4 ms | 2 / 18,5 ms |
| odebrano → spoczynek | 0 / 9,0 ms | 0 / 8,7 ms | 0 / 8,6 ms | 0 / 13,7 ms |

### Ustawienia, działanie w tle i powiadomienia

- Ustawienia są w `~/.config/beam/settings.json`. Puste pola oznaczają wartości domyślne.
- Beam może wystartować przed połączeniem z Wi-Fi: zacznie szukać, gdy komputer dostanie adres.
- Zmiana folderu działa od następnej przesyłki. Trwająca kończy się w poprzednim.
- Autostart uruchamia `beam --gapplication-service`: to wbudowana opcja GApplication, start bez
  pokazywania okna.
- Powiadomienia i portal Background wymagają zainstalowanego pliku `.desktop`, więc do prób służy
  Flatpak w profilu Devel.
- Zamknięcie okna albo Ctrl+Q w trakcie przesyłania pyta „Czy przerwać przesyłanie?” (przy działaniu
  w tle zamknięcie okna niczego nie przerywa, więc nie pyta). Przed wyjściem Beam mówi drugiej
  stronie, że anulował, i czeka na to najwyżej 5 s; tak samo przy wylogowaniu.
- Po wysłaniu bez okna przychodzi powiadomienie z wynikiem, a okno jest zwalniane z pamięci.
- Nieudane przesyłanie podaje powód: brak miejsca na dysku, folder bez możliwości zapisu, nieczytelny
  plik (z nazwą), błąd zgłoszony przez drugą stronę. „Połączenie zostało przerwane” tylko wtedy, gdy
  naprawdę zostało.
- Zapory nie wykrywamy. Jest tylko wskazówka „Nie widać urządzeń?” przy pustej liście.
- „Odebrano N plików” ma przycisk „Otwórz folder” (przy folderze otwiera odebrany folder), a kliknięcie
  powiadomienia otwiera okno na stronie wyniku. Jest zwykłe: przycisk pojawia się pod kursorem. Pilna
  jest tylko prośba o odbiór, bo na nią jest minuta; pilne powiadomienia GNOME pokazuje także w trybie
  „Nie przeszkadzać” i zostawia na ekranie.
- **Niewyjaśnione: okno raz nie otworzyło się z tła** (2027-01-01). W sesji testowej Beam działał w tle, a drugie
  uruchomienie nie pokazało okna przez 25 s. W logach nie ma błędu, ale próba nie zapisała, czy prośba o okno dotarła do
  Beama. W kodzie okno jest pokazywane zawsze. 565 następnych otwarć się udało (w tym 400 w pomiarach 0.6.7 i 0.6.8), także
  przy wyczerpanym limicie inotify i przy startach innych sesji obok. Jeśli to się powtórzy, trzeba od razu zapisać
  stos Beama (`gdb -batch -ex bt`).

### Testy a sesja użytkownika

Testy nigdy nie dotykają prawdziwej sesji: żadnych zmian w `/tmp/.X11-unix`, gniazdach Wayland ani
usługach katalogu domowego. Każda sesja testowa ma własny katalog domowy, własne `XDG_RUNTIME_DIR`
i własne gniazda. Wszystkie skrypty i próby uruchamiają Beam tylko przez `build-aux/sesja.sh`.
Ta sesja:

- zasłania całe `/tmp`, `/run/user` i `/dev/shm` własnymi, z limitem rozmiaru, a prawdziwy katalog domowy
  pozwala tylko czytać;
- ma własne szyny D-Bus, sieć, procesy i GNOME Shell bez X, a urządzeń USB nie widzi;
- ma niski limit inotify (48 z 128 obserwatorów, które system daje użytkownikowi), żeby nie zabrakło ich
  innym programom;
- uruchamia tylko wymienione w niej usługi: bez indeksowania plików, synchronizacji i rozszerzeń Nautilusa;
- znika razem z poleceniem, najpóźniej po 10 minutach.

Test sprawdza to, co widać od razu: nie rozwija sam powiadomień.

### Budowanie, Flatpak i strona

Wzór: Harvest. Meson woła cargo (`build/cargo`), profil `development` to osobna aplikacja
`me.bojanowski.Beam.Devel` z pasami na ikonie.

- **Teksty** w kodzie są po angielsku (gettext), polskie w `po/pl.po` według zasad tłumaczenia
  z Kadru i Harvest, a słownictwo według ankiety polskiego zespołu GNOME z listopada 2026: „folder” →
  „folder”, „directory” → „katalog”, „Edit” → „Edytuj”, pora → „Godzina”, czas trwania → „Czas”.
  „Preferences” → „Preferencje”. Tekst z liczbą idzie przez
  `ngettext`, a wartości wstawia `i18n::fill`. Po zmianie: `ninja -C build beam-update-po`.
- **Flatpak** (`build-aux/flatpak/`): uprawnienia to sieć, folder „Pobrane”, dźwięk i odczyt nazwy
  komputera (`org.freedesktop.hostname1`). Inne foldery, powiadomienia, tło i autostart idą przez portale.
  Folder wybrany przez portal program widzi pod inną ścieżką; prawdziwą czyta z atrybutu pliku.
- **Certyfikat i ustawienia** są w `~/.var/app/<ID>/config/beam/`, więc Flatpak jest dla innych
  urządzeń nowym urządzeniem.
- Po zmianie `Cargo.lock`: `build-aux/flatpak/cargo-sources.py` i `build-aux/third-party-licenses.py`.
- **Zrzuty** robi `build-aux/zrzuty.sh`: prawdziwa aplikacja w prywatnym GNOME Shell, ze zmyślonymi
  urządzeniami z `tests/peer.py`. Każde wydanie ma na stronie własny folder.
- **Strona** jest w `website/`, publikuje ją ręcznie uruchamiany workflow `website.yml`.
