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
- **Etap 5:** Flatpak, tłumaczenia, metainfo, ikona

## Poza MVP

PIN, ulubione, udostępnianie przez link, integracja z Nautilusem.

## Zasady

- Nie używamy nazwy „LocalSend” w nazwie aplikacji; w opisie „zgodne z protokołem LocalSend”.

## Zasady wyglądu

- Wzór: Warp. Z LocalSend bierzemy tylko protokół. GNOME HIG, tylko styl libadwaita, bez własnego CSS.
- Dwie karty w nagłówku (AdwViewSwitcher): „Wyślij” i „Odbierz”.
- Każdy krok to osobna, wyśrodkowana strona (AdwStatusPage) z dużymi przyciskami (styl pill),
  przejścia przez AdwNavigationView.
- Wyślij: start („Wyślij pliki”, „Przeciągnij pliki tutaj lub wybierz je”, przyciski „Wybierz pliki”
  i „Wyślij tekst”; upuszczenie plików w dowolnym miejscu okna) → „Wybierz urządzenie” (lista
  urządzeń) → przesyłanie („Czekanie na akceptację…”, potem pasek postępu, „Anuluj”) → koniec
  („Wysłano”, „Gotowe”).
- Odbierz: spoczynek („Gotowy do odbioru”, „Widoczny jako »<nazwa>«”) → prośba („<urządzenie> chce
  wysłać N plików (rozmiar)”, „Odrzuć” / „Przyjmij”; aplikacja sama przełącza się na tę kartę) →
  postęp → koniec („Odebrano N plików”, „Otwórz folder”, „Gotowe”). Tekst: strona z tekstem,
  „Kopiuj” i „Gotowe”.
- Ustawienia (AdwPreferencesDialog) i „Zakończ” są w menu głównym w nagłówku.
- Powiadomienia systemowe tylko wtedy, gdy okno jest ukryte lub nieaktywne.

## Stan

Etapy 1–4 są gotowe.

### Wykrywanie i tożsamość urządzeń

- Urządzenie rozpoznajemy po odcisku: SHA-256 jego certyfikatu self-signed. Nasz certyfikat jest
  w `~/.config/beam/` (`cert.pem`, `key.pem`).
- Oficjalna aplikacja przedstawia certyfikat przy każdym połączeniu i wymaga go od innych. My też:
  bez certyfikatu nie ma połączenia, a przy niezgodnym odcisku `/register` jest pomijane,
  a `/prepare-upload` odrzucane (403).
- Na ogłoszenie odpowiadamy `POST /register`, sprawdzając przy tym certyfikat. Dopiero wtedy
  urządzenie trafia na listę. Gdy nie da się połączyć, odpowiadamy przez UDP.
- Urządzeń z wyłączonym szyfrowaniem (`http`) nie pokazujemy, bo nie da się ich sprawdzić.
- Ogłoszenie wysyłamy 3 razy po starcie (po 100, 500 i 2000 ms), jak oficjalna aplikacja.

### Wysyłanie i odbieranie

Tam, gdzie specyfikacja milczy:

- Sam tekst to jeden plik `text/plain` z treścią w `preview`, do 16 KiB (jak w oficjalnej
  aplikacji). Odbiorca odpowiada 204. Dłuższy tekst idzie jako plik `.txt`.
- Brak odpowiedzi użytkownika przez 60 s to odrzucenie (403).
- Gdy nadawca zamilknie na 30 s w trakcie pliku, plik przepada. Sesja bez przesyłania kończy się
  najpóźniej po minucie, żeby nie blokować innych.
- `POST /cancel` działa w obie strony: odbiorca też może nim przerwać nasze wysyłanie.
- Zamknięcie Beam w trakcie odbierania usuwa niepełne pliki.

### Ustawienia, działanie w tle i powiadomienia

- Ustawienia są w `~/.config/beam/settings.json`. Puste pola oznaczają wartości domyślne.
- Zmiana nazwy lub sieci uruchamia wykrywanie od nowa, razem z ogłoszeniem. Dzięki temu Beam
  może wystartować przed połączeniem z Wi-Fi.
- Zmiana folderu działa od następnej przesyłki. Trwająca kończy się w poprzednim.
- Autostart uruchamia `beam --gapplication-service`: to wbudowana opcja GApplication, start bez
  pokazywania okna.
- Powiadomienia i portal Background wymagają zainstalowanego pliku `.desktop`. Do czasu Flatpaka
  instaluje go polecenie (w katalogu projektu, po `cargo build`):

  ```sh
  sed "s|^Exec=beam|Exec=$PWD/target/debug/beam|" data/me.bojanowski.Beam.desktop \
    > ~/.local/share/applications/me.bojanowski.Beam.desktop
  ```

- Zapory nie wykrywamy. Jest tylko wskazówka „Nie widzisz urządzeń?” przy pustej liście.
- Flatpak (etap 5) potrzebuje dostępu do `org.freedesktop.hostname1` na szynie systemowej, żeby
  odczytać nazwę komputera.

## Na później

- Foldery z podkatalogami. Na razie Beam ich nie wysyła, a przychodzące pliki zapisuje bez
  podkatalogów.
- Oryginalne daty plików.
