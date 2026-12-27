# Tijdwaarneming, baanbeeld en borden

De desk telt ronden op **één finishlus**. Kies bij **Tijdwaarneming** één bron. Gebruik een aparte oefenwedstrijd om de klok, de lussen, de chips en de borden te controleren. Een geslaagde poorttest betekent niet dat de decoder geldige metingen levert.

1. Laad het evenement, controleer de transponders bij **Deelnemers** en zet de desk op **Actief**.
2. Kies **Wedstrijd → Begin · Verwerken**. Verbind de hardware nu al, vóór **Start**. De simulator gebruikt juist tijden vanaf **Start**. Bij **Tijdwaarneming** kies je **1×**, **5×** of **10×**; die snelheid kun je tijdens de wedstrijd wisselen.
3. Controleer de **tijd en tijdzone** van pc, decoder en server. Kies een echte finishlus, nooit een tussenpunt. Laat een bekende chip passeren en controleer **Laatste doorkomsten**. Vóór de start en tijdens een pauze telt de desk geen ronden.
4. Druk op **Start**. Controleer dat één passage precies één geldige meting oplevert. Bij een verbroken verbinding: controleer de bron, verbind opnieuw en vergelijk met de registratie van de tijdwaarnemer. **Alle passings ophalen** werkt voor de simulator, P3, Ubidium en X2. AMM Converter en de JSONL-bridge sturen alleen wat het andere programma doorgeeft. Corrigeer ontbrekende ronden pas na controle.

## AMB / MYLAPS P3 rechtstreeks

Kies **AMB · P3** voor een decoder die het P3-protocol spreekt: AMBrc, RC4, DR5, AMBmx3, TranX3, ChipX/ProChip over LAN en BIB. De decoder luistert standaard op TCP-poort `5403` en laat maximaal vier verbindingen tegelijk toe. Er is geen AMM Converter en geen MYLAPS SDK nodig.

- Vul het IP-adres van de decoder in en poort `5403`. Klik op **Verbinden**. Gebruik alleen een vertrouwd timingnetwerk. Deel de poort niet via internet.
- Dezelfde P3-berichten komen ook binnen via **P3 serieel**, een seriële kabel of USB-adapter. Standaard 9600 baud, 8 databits, geen pariteit, 1 stopbit, geen handshake. Kies een andere poort dan het scorebord of rondebord.
- De desk leest PASSING-records met passingnummer, transponder of transpondercode, hits, sterkte en decodernummer. Gebruik dezelfde chipnotatie bij **Deelnemers**. Een bericht mag maximaal 4096 bytes zijn.
- Heeft het record een UTC-tijd, dan gebruikt de desk die. Anders gebruikt de desk de RTC-tijd. Staat de decoderklok op UTC, vink **Decoderklok staat op UTC** aan. Anders leest de desk de RTC als Amsterdamse tijd, dezelfde regel als AMM Converter zonder UTC-synchronisatie. Controleer één bekende passage in **Laatste doorkomsten**.
- De desk stuurt elke seconde een PING. **Alle passings ophalen** vraagt de decoder om opgeslagen passings opnieuw te sturen. De desk telt alleen doorkomsten vanaf Start en slaat een al ontvangen passingnummer over. Hoeveel de decoder bewaart, hangt van het apparaat af.
- Deze ingang is gebouwd op de openbaar beschreven P3-records. Controleer de echte decoder, de klok en een proefpassage op de baan voordat je hem inzet. X2, MYLAPS-cloud, USB-ProChip en ProChip Smart in TCP-servermodus horen hier niet bij.

## AMB / ProChip via AMM Converter

Gebruik een door [AMM Converter ondersteunde decoder](https://www.ammconverter.eu/docs/intro/supported-decoders/). Installeer de converter zelf volgens de voorschriften van de leverancier. Gebruik de [WebSocket-uitvoer](https://www.ammconverter.eu/docs/intro/websockets/) van `ammc-amb`, bijvoorbeeld `ammc-amb -w 9000 <decoder-IP>` (Windows: `ammc-amb.exe`). Dit is niet de aparte ProChip Smart TCP-server of X2.

- Kies **AMB · AMMC**. Vul het adres van de **converter** in (op dezelfde pc: `127.0.0.1`) en de gekozen WebSocket-poort, standaard `9000`. Klik op **Verbinden**. Gebruik alleen een vertrouwd timingnetwerk: deze WebSocket is niet versleuteld. Deel de poort niet via internet.
- Vul **Finishlus-ID** exact in als de converter `loop_id` meestuurt. Laat het alleen leeg voor een specifieke finishbron zonder lus-ID. Andere lussen tellen niet. Als de ingestelde en ontvangen aanwezigheid van een lus-ID niet overeenkomen, stopt de invoer met een melding.
- **Verbonden** bevestigt de WebSocket, niet de verbinding tussen converter en decoder. De desk verwerkt [PASSING-berichten](https://www.ammconverter.eu/docs/decoders/amb/) met `transponder` (anders `tran_code`), een absolute `utc_time` of `rtc_time` met tijdzone, en optioneel `decoder_id`, `hits` en `strength`. Gebruik dezelfde chipnotatie bij **Deelnemers**. Een bericht mag maximaal 4096 bytes zijn.
- AMM Converter blijft bruikbaar als je de converter al gebruikt, of als je een finishlus-ID wilt filteren. De afzonderlijke **JSONL-bridge** blijft bruikbaar voor eigen apparatuur met [dit formaat](../samples/decoder.jsonl). Verbind nooit de bridge- of simulatorinvoer met een ruwe decoderpoort. Gebruik daarvoor **AMB · P3**.
- AMM Converter en de JSONL-bridge sturen alleen wat het andere programma doorgeeft. Die bronnen kunnen geen eerdere passings opvragen. Controleer een onderbreking dan zelf. De simulator kan de eigen geschiedenis wel opnieuw ophalen.

## RACE RESULT Ubidium

Kies **Ubidium** en vul het IP-adres of de hostnaam van het apparaat, de gRPC-poort (standaard `443`) en het eigen apparaat-ID (bijvoorbeeld `U-40153`) in. De desk gebruikt [ubidium-rs](https://crates.io/crates/ubidium-rs) en controleert het TLS-certificaat met het apparaat-ID en de RACE RESULT-certificaatautoriteit. Er is geen AMM Converter of MYLAPS SDK nodig.

- Kies de **Finishingang** met de exacte naam van de ingang (`src.input`) of geef een **Actieve lus-ID** op. Vul beide alleen in als beide moeten overeenkomen. Passieve transponders hebben geen actieve lus: vul daarvoor alleen de finishingang in.
- Gebruik `transponder.id` bij **Deelnemers**. De desk verwerkt de UTC-tijd van de [passage](https://www.raceresult.com/en/support/kb?id=33069), niet het tijdstip van ontvangst. Een markering telt nooit als ronde. Herhaalde meldingen met hetzelfde apparaat-ID en passage-ID tellen maar één keer in de wedstrijd.
- **Verbinden** opent eerst een abonnement op nieuwe metingen. **Alle passings ophalen** vraagt daarna het huidige Ubidium-bestand opnieuw op en blijft luisteren. De desk telt alleen doorkomsten vanaf Start en slaat een al ontvangen passage-ID over. De desk bedient geen knoppen van het apparaat, maakt geen nieuw bestand en wijzigt geen instellingen of tijden.

## MYLAPS X2 Server via de eigen SDK-installatie

De desktop bevat geen MYLAPS-bibliotheken. Voor deze ingang heb je een [geautoriseerde MYLAPS SDK](https://help.mylaps.com/s/article/Where-can-I-find-the-X2-SDK?language=en_US), een X2-serveraccount met leestoegang tot passings en het nummer van de finishlus nodig. Een Supabase-account is hiervoor niet bruikbaar.

De meegeleverde [lezer](../adapters/x2/reader.cpp) gebruikt de [publieke C-interface](https://developer.mylaps.com/sdkdoc/sdk_languages_c.html) en een [live abonnement op passings](https://developer.mylaps.com/sdkdoc/sdk_resenddata.html). Bouw hem met CMake 3.18+, een C++17-compiler en de headers en importbibliotheek van **jouw SDK-versie**. Voorbeeld voor Windows met Visual Studio en een 32-bits SDK, vanuit de map `marathon-manager`:

```powershell
cmake -S adapters/x2 -B build/x2 -A Win32 "-DX2_INCLUDE_DIR=C:/MYLAPS/include" "-DX2_LIBRARY=C:/MYLAPS/lib/MylapsSDK.lib"
cmake --build build/x2 --config Release
```

Pas de paden aan. Kies `-A x64` voor een 64-bits SDK. Maak de bijbehorende SDK-runtime beschikbaar voor `marathon-x2.exe` volgens de leverancier. De lezer draait als apart proces; de desk zelf kan 64-bits blijven. Op Linux kan dit alleen met een voor Linux geleverde, passende SDK: gebruik dezelfde CMake-opties zonder `-A`, met de eigen Linux-paden. Een Windows-DLL werkt niet rechtstreeks op Linux.

1. Kies **X2 SDK → SDK-lezer kiezen…** en selecteer de zelfgebouwde `marathon-x2.exe` of `marathon-x2`. Controleer het getoonde pad. Dit programma krijgt je aanmeldgegevens: kies nooit een onbekend bestand.
2. Vul de **X2-server**, **Finishlus-ID**, **X2-gebruiker** en het wachtwoord in. Het wachtwoord gaat alleen via de invoerpijp naar de gekozen lezer. De desk schrijft het niet naar schijf, de opdrachtregel, logboeken of de database.
3. Gebruik bij de rijders het numerieke `transponderid`. De desk accepteert alleen de gekozen `loopid` en gebruikt de UTC-tijd van de doorkomst, niet de ontvangsttijd. Deze lezer levert geen hits of signaalsterkte; die velden zijn nul. Een niet-gesynchroniseerde verbinding wordt niet gestart. Een verschil van meer dan vijf seconden tussen server en desk blokkeert de aanmelding; dat is een grove controle, geen kalibratie.
4. **Alle passings ophalen** vraagt de X2-server om passings vanaf de wedstrijdstart, of vanaf het laatste uur als de klok nog niet loopt. Al ontvangen doorkomsten blijven één keer staan. Bouw de lezer opnieuw als je een oudere `marathon-x2` gebruikt.

De X2-proceskoppeling wordt getest met een lokale testimplementatie van de callbacks, niet met de distributie van de leverancier. Controleer de echte SDK-versie, architectuur, kloksynchronisatie en proefpassages op de baan voordat je deze ingang inzet.

## Baanbeeld

Open **Wedstrijd → Baanbeeld**. De finishlijn, beennummers, leider, ronden en groepen volgen de huidige stand. De positie tussen twee doorkomsten is **een schatting**, geen GPS- of sectormeting. De desk gebruikt de verstreken wedstrijdtijd sinds de laatste getelde ronde gedeeld door de laatste rondetijd. Een schatting vervalt na één rondetijd zonder nieuwe meting en verandert de telling nooit. Een startmeting is nog geen ronde.

Bij **Stil leggen** staan de markers stil. Dicht bij elkaar rijdende deelnemers delen een markering; wijs die aan voor details. **Vóór het peloton** telt actuele schattingen van rijders die een hogere ronde hebben dan het peloton. De leider kan ook in het peloton rijden. **Namen** bepaalt of namen in het baanbeeld verschijnen.

## Seriële uitgangen

Onder **Borden** hebben **Scorebord** en **Rondebord** ieder een eigen profiel, poort en voorbeeld. Stel ze los van elkaar in. Gebruik twee verschillende poorten, bijvoorbeeld `COM3` en `COM4` op Windows of `/dev/ttyUSB0` en `/dev/ttyUSB1` op Linux. **Poorten zoeken** inventariseert de lokale poorten; handmatig invoeren kan ook. Gebruik op Linux de toegangsrechten van je distributie voor seriële apparaten. Start de desk niet als root.

Controleer het voorbeeld en de instellingen van de ontvanger vóór **Verbinden en verzenden**. Die knop stuurt direct de eerste stand voor de geladen wedstrijd. Daarna gaan alleen wijzigingen naar de poort. **Opnieuw verzenden** herhaalt de stand. Beide uitgangen stoppen bij een wedstrijdwissel. **Verbreken** wist het fysieke scherm niet. Een geslaagde schrijfactie bewijst geen ontvangst. Controleer het bord zelf.

- **MarathonManager · ASCII-stand (MM1)** is een eigen formaat voor een geschikte ontvanger. Standaard 9600 baud, 8N1, geen handshake. Eén kopregel: `MM1|fase|UU:MM:SS|kopronde|pelotonronde|te_gaan`. Daarna maximaal 10 getekende wedstrijdrijders in de volgorde van de stand: `positie|beennummer|ronden|status` en desgewenst `|naam`. Laatste regel: `END`. Elke regel eindigt met CRLF. Beennummers en namen zijn maximaal 16 en 32 tekens; niet-afdrukbare tekens, niet-ASCII en `|` worden `?`. Namen staan standaard uit. Dit is geen universeel scorebordprotocol.
- **Tijdteam DWD Runtime · Anatec**: uitsluitend de wedstrijdtijd, geen klassement. 2400 baud, 8N1, geen handshake; twaalf spaties, `UU:MM:SS`, CR. Zie [Tijdteam, §4–5](https://www.tijdteam.nl/tijdteam/insite/downloads/ard105.pdf). Niet geschikt voor alle Anatec-borden.
- **Ronden te gaan**: resterende ronden als decimale cijfers met CR of CRLF, na de finish `0`. Standaard 9600 baud, 8N1, geen handshake.
- **Electro-Numerics RACECLOCK XL** met RD-optie: zet de ontvanger zelf in modus `rd`. 9600 baud, 8N1, geen handshake; `C` gevolgd door de resterende ronden als cijfers, zonder regeleinde. Zie [handleiding, §4.1](https://raceclock.com/wp-content/uploads/2018/05/Raceclock_XL_Owners_Manual.pdf).

Alleen met overeenkomstige apparatuur gebruiken. Controleer bij een ander bord het exacte merk, model, serieel formaat, bekabeling en de handleiding. Een passende stekker of baudrate alleen is niet voldoende.
