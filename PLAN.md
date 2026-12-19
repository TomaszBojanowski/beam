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

## Wykrywanie: co działa, a co zostało na etap 2

Oficjalna aplikacja (od 1.18) dodaje urządzenie do listy dopiero po udanym
`POST /api/localsend/v2/register` przez HTTPS, z certyfikatem zgodnym z ogłoszonym odciskiem.
Samo ogłoszenie UDP nie wystarcza i nigdy nie odpowiada ona przez UDP.

Dlatego do etapu 1 przeszła z etapu 2 część potrzebna do wykrywania:

- certyfikat self-signed w `~/.config/beam/` (`cert.pem`, `key.pem`), odcisk = SHA-256 certyfikatu,
- serwer HTTPS na porcie 53317 z `POST /register` i `GET /info`,
- ogłoszenie wysyłane 3 razy po starcie (po 100, 500 i 2000 ms), jak w oficjalnej aplikacji.

Na etap 2 zostaje:

- **Odpowiedź na ogłoszenie przez HTTP.** Specyfikacja (3.1) każe najpierw wysłać
  `POST /register` do nadawcy, a UDP traktuje jako rozwiązanie zapasowe. Na razie odpowiadamy
  tylko przez UDP (`announce: false`); oficjalna aplikacja łączy się wtedy z nami sama.
- **Odcisk z `/register` nie jest sprawdzany** (podaje go nadawca). Przed wysyłaniem plików trzeba
  go porównać z certyfikatem urządzenia.
