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

## Stan

Etapy 1 i 2 są gotowe.

### Wykrywanie

Oficjalna aplikacja (od 1.18) dodaje urządzenie do listy dopiero po udanym
`POST /api/localsend/v2/register` przez HTTPS, z certyfikatem zgodnym z ogłoszonym odciskiem.
Samo ogłoszenie UDP nie wystarcza i nigdy nie odpowiada ona przez UDP.

- Certyfikat self-signed jest w `~/.config/beam/` (`cert.pem`, `key.pem`), odcisk = SHA-256 certyfikatu.
- Ogłoszenie wysyłamy 3 razy po starcie (po 100, 500 i 2000 ms), jak oficjalna aplikacja.

### Odbieranie

Tam, gdzie specyfikacja milczy:

- Sam tekst to jeden plik `text/*` z treścią w `preview`, do 16 KiB (jak w oficjalnej aplikacji).
  Odpowiadamy od razu 204, dłuższy tekst przychodzi jako plik.
- Brak odpowiedzi użytkownika przez 60 s to odrzucenie (403).
- Gdy nadawca zamilknie na 30 s w trakcie pliku, plik przepada. Sesja bez przesyłania kończy się
  najpóźniej po minucie, żeby nie blokować innych.
- Z nazwy pliku zostaje tylko ostatni człon, więc foldery przychodzą jako pojedyncze pliki.

### Na etap 3

- **Odpowiedź na ogłoszenie przez HTTP.** Specyfikacja (3.1) każe najpierw wysłać
  `POST /register` do nadawcy, a UDP traktuje jako rozwiązanie zapasowe. Na razie odpowiadamy
  tylko przez UDP (`announce: false`); oficjalna aplikacja łączy się wtedy z nami sama.
  Wymaga klienta HTTPS, który i tak powstanie przy wysyłaniu.
- **Odcisk nadawcy nie jest sprawdzany** (podaje go sam w `/register` i `/prepare-upload`). Przed
  wysyłaniem plików trzeba go porównać z certyfikatem urządzenia.
