# Beam — plan

Natywna aplikacja GNOME (Rust, GTK4, libadwaita) zgodna z protokołem LocalSend v2.
App ID: `me.bojanowski.Beam`.

Jedyne źródło prawdy o protokole: <https://github.com/localsend/protocol> (README, v2).

## Etapy

- **Etap 1:** szkielet + wykrywanie urządzeń (lista urządzeń w oknie)
- **Etap 2:** odbieranie (serwer HTTPS z certyfikatem self-signed, okno akceptacji,
  zapis do `~/Pobrane`, odbiór tekstu)
- **Etap 3:** wysyłanie (pliki, przeciąganie, tekst, postęp, anulowanie)
- **Etap 4:** ustawienia (nazwa urządzenia, folder), działanie w tle, komunikat
  o firewallu (port 53317)
- **Etap 5:** Flatpak, tłumaczenia, metainfo, ikona

## Poza MVP

PIN, ulubione, udostępnianie przez link, integracja z Nautilusem.

## Zasady

- Nie używamy nazwy „LocalSend” w nazwie aplikacji; w opisie „zgodne z protokołem LocalSend”.

## Zasady wyglądu

- Z LocalSend bierzemy tylko protokół. Wygląd i zachowanie wzorujemy na aplikacjach GNOME
  (wzory: Warp, Packet), zgodnie z GNOME HIG.
- Jedno okno, bez zakładek: na środku lista urządzeń.
- Wysyłanie: kliknięcie urządzenia otwiera wybór plików; można też przeciągnąć pliki
  na wiersz urządzenia.
- Odbiór: powiadomienie systemowe z „Przyjmij” / „Odrzuć”; przy otwartym oknie AdwAlertDialog.
- Postęp przesyłania pokazujemy w wierszu urządzenia, bez osobnych ekranów.
- Ustawienia tylko: nazwa urządzenia i folder zapisu, w AdwPreferencesDialog.
- Żadnych własnych kolorów, motywów ani stylów CSS — tylko styl libadwaita.

## Przeniesione z etapu 1 do etapu 2

- **Odpowiedź na ogłoszenie przez HTTP.** Specyfikacja (3.1) każe najpierw wysłać
  `POST /api/localsend/v2/register` do nadawcy, a UDP traktuje jako rozwiązanie zapasowe.
  Na razie odpowiadamy tylko przez UDP (`announce: false`).
- **Obsługa `POST /api/localsend/v2/register` po naszej stronie.** Ogłaszamy
  `https` i port 53317, ale nic tam jeszcze nie nasłuchuje. Inne urządzenia dostają odmowę
  połączenia i powinny odpowiedzieć zapasowo przez UDP.
- **Odcisk urządzenia.** Przy HTTPS ma to być SHA-256 certyfikatu (specyfikacja, rozdz. 2).
  Na razie jest losowy, w `~/.config/beam/fingerprint`.
