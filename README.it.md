<p align="center">
  <img src="docs/icon.png" width="128" height="128" alt="Logo Katydid">
</p>

<h1 align="center">Katydid</h1>

<p align="center">
  <strong>Sottotitoli tradotti in diretta, note di riunione, interpretariato vocale e doppiaggio video, con l'AI che gira sul tuo computer.</strong><br>
  Nessuna API Key. Nessun Ollama o LM Studio da installare. Nessun bot intrusivo nelle tue call.
</p>

<p align="center">
  <a href="https://github.com/RRimoe/Katydid/releases"><img src="https://img.shields.io/badge/Versione-v0.6.6-00C885?style=for-the-badge&logoColor=091311" alt="Versione v0.6.6"></a>
  &nbsp;
  <a href="README.it.md"><img src="https://img.shields.io/badge/Italiano-Attivo-1C212C?style=for-the-badge" alt="Italiano"></a>
  &nbsp;
  <a href="README.md"><img src="https://img.shields.io/badge/English-Read%20in%20English-0F1218?style=for-the-badge" alt="Read in English"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%2F11-0F1218?logo=windows&logoColor=00C885" alt="Windows 10/11">
  <img src="https://img.shields.io/badge/macOS-14.4%2B-0F1218?logo=apple&logoColor=00C885" alt="macOS 14.4+">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%2022.04%2B-0F1218?logo=ubuntu&logoColor=00C885" alt="Linux Ubuntu 22.04+">
  <img src="https://img.shields.io/badge/Sidecar-Rust-0F1218?logo=rust&logoColor=00C885" alt="Rust Sidecar">
  <img src="https://img.shields.io/badge/Licenza-Apache--2.0-0F1218" alt="Licenza Apache-2.0">
</p>

<p align="center">
  <a href="#scarica">Scarica</a> ·
  <a href="#doppia-un-video">Doppia un video</a> ·
  <a href="#funzionalità-principali">Funzionalità</a> ·
  <a href="#profili-hardware-1-click-e-stack-ai-locale">Profili hardware</a> ·
  <a href="#cosa-va-online">Cosa va online</a> ·
  <a href="CHANGELOG.md">Novità</a>
</p>

---

**Katydid** è un fork in tema scuro, zero-config e local-first di [Cicada](https://github.com/wquguru/cicada), progettato per riunioni multilingue, call di lavoro e dirette streaming senza attrito. Cattura direttamente l'audio di sistema senza far entrare bot nella riunione, genera sottotitoli bilingue e note strutturate in tempo reale, distingue gli interlocutori in locale e traduce la tua voce nella call. Doppia anche interi video in un'altra lingua, con voci vicine a quelle originali.

Al posto di chiedere API Key, URL locali, porte o l'installazione manuale di software esterni come Ollama o LM Studio, Katydid integra un motore sidecar cross-platform in Rust (`katydid-sidecar`) che rileva automaticamente CPU/GPU, offre **3 profili hardware 1-Click**, scarica i modelli che servono al profilo scelto e li rimuove dalla memoria appena la chiamata termina.

<p align="center">
  <img src="docs/screenshot-main.png" width="860" alt="Interfaccia scura di Katydid con note di riunione strutturate, conclusioni, attività e argomenti">
</p>

---

## Punti di forza

- **AI Locale Zero-Config**: nessuna API Key, nessun indirizzo manuale, nessun tool esterno da configurare. Apri Katydid, scegli un profilo e inizia ad ascoltare.
- **3 Profili Hardware 1-Click**: accoppiate leggere e pre-tarate di Trascrizione (STT) + Traduzione/Note (LLM) per laptop solo CPU, GPU da 8 GB / Apple Silicon e GPU da 12 GB+.
- **Auto-rilevamento Accelerazione Hardware**: usa la scheda grafica ogni volta che c'è, tramite **Vulkan** (NVIDIA, AMD, Intel) o **Metal** (Apple Silicon): carica quanto sta nella memoria libera dei modelli di traduzione e voce e lascia il resto alla CPU. Su Windows, con schede NVIDIA, Whisper usa anche **CUDA**.
- **Gestione Dinamica della Memoria (Anti-Swap)**: controlla RAM e VRAM libere prima di ogni call, scala automaticamente su un profilo più leggero se la memoria scarseggia e rimuove i modelli dalla memoria quando chiudi la riunione. Su Windows i modelli si caricano all'apertura dell'app e restano in memoria (circa 4,5 GB con il profilo Leggero), così l'ascolto parte subito; un interruttore lo disattiva.
- **Riunione o Video (Windows)**: la modalità Video mostra solo la traduzione mentre viene scritta, senza interlocutori né note, per il minimo ritardo.
- **Doppia un video (novità della 0.5.0)**: incolla un link o trascina un file: Katydid traduce le battute, le recita con una voce clonata da chi parla, conserva musica ed effetti e salva un MP4 o MKV con entrambe le tracce audio ed entrambi i sottotitoli. Vedi [Doppia un video](#doppia-un-video).
- **Sottotitoli da un link (Windows, novità della 0.6.0)**: dai prima a Katydid il link del video: ascolta e traduce in anticipo, poi mostra ogni sottotitolo insieme alla voce. Vedi [Sottotitoli da un link](#sottotitoli-da-un-link).
- **Modalità locale**: con il servizio AI locale di Katydid e il suo interruttore offline attivi (entrambi predefiniti), trascrizione, traduzione, note e voci girano sul tuo computer e Google Traduttore non viene mai chiamato. Registrazioni, archivio e impronte vocali restano solo sul tuo computer. Alcune cose vanno comunque online: vedi [Cosa va online](#cosa-va-online).
- **VAD integrato e impostazioni pre-tarate**: il filtro Voice Activity Detection taglia i silenzi prima della trascrizione; context window da `8192` token, Flash Attention e prompt brevi per la traduzione sono già pre-impostati nel manifest.
- **Tema Scuro Katydid & Interfaccia in Italiano**: interfaccia scura coerente su Windows, macOS e Linux, localizzata in **Italiano**, **Inglese**, **Cinese**, **Giapponese** e **Coreano**.
- **Setup guidato del microfono virtuale**: installazione facoltativa di **VB-Cable** direttamente nell'installer Windows (con verifica SHA-256), microfono virtuale automatico PipeWire/PulseAudio su Linux e guida 1-Click per BlackHole 2ch su macOS.
- **Manifest dei modelli**: modelli consigliati, link Hugging Face quantizzati e prompt sono gestiti in [`sidecar/models-manifest.json`](sidecar/models-manifest.json). All'avvio il sidecar scarica la versione aggiornata da questo repository e, se è offline, usa la copia in cache o quella inclusa.

---

## Scarica

Prendi l'ultima versione dalla **[pagina delle release](https://github.com/RRimoe/Katydid/releases/latest)**.

| Sistema | File | Installazione |
|---|---|---|
| **Windows** 10 (2004) o 11 | `Katydid-<versione>-Windows-x64.exe` | Doppio clic; non servono i permessi di amministratore. Se SmartScreen lo blocca: **Ulteriori informazioni › Esegui comunque**. |
| **macOS** 14.4 o successivo | `Katydid-<versione>-macOS-AppleSilicon.dmg` o `-Intel.dmg` | Aprilo e trascina **Katydid** in **Applicazioni**. Se macOS blocca il primo avvio: **Impostazioni di Sistema › Privacy e sicurezza › Apri comunque**. |
| **Linux** Ubuntu 22.04 o 24.04 | `Katydid-<versione>-Linux.tar.gz` | `tar xzf Katydid-<versione>-Linux.tar.gz && katydid-linux/install.sh` |

Poi apri Katydid, scegli un profilo hardware e aspetta il download dei suoi modelli, circa 4-7,5 GB a seconda del profilo. Il doppiaggio scarica i suoi componenti la prima volta che lo usi.

---

## Sottotitoli da un link

I sottotitoli dal vivo arrivano un attimo dopo la voce, perché una frase va prima ascoltata e poi tradotta. Su Windows, **Sottotitoli da un link** nel pannello della barra delle applicazioni toglie questo ritardo:

1. Incolla il link del video, o trascina un file, e scegli la lingua. Katydid scarica solo l'audio, poi lo trascrive e lo traduce.
2. Quando la barra in fondo allo schermo te lo dice, avvia il video nel browser o nel lettore, con l'audio acceso. Non serve aspettare tutto il video: Katydid continua a preparare più avanti di te. Su un computer senza scheda grafica, e con chi parla veloce, può chiederti di aspettare un po' di più.
3. Katydid confronta l'audio del computer con quello scaricato, così sa a che punto sei. Segue pause, salti e velocità 0,75x, 1,25x e 1,5x, e aspetta mentre passa una pubblicità.

Capisce 25 lingue europee, giapponese, coreano, cinese e cantonese. Il video dev'essere scaricabile da `yt-dlp` senza accesso. Se il video è muto, Katydid non può capire a che punto sei.

---

## Doppia un video

<p align="center">
  <img src="docs/screenshot-dub.it.png" width="680" alt="Finestra Doppia un video di Katydid con il campo per il link, la lingua, la qualità e due video di esempio"><br>
  <sub>La finestra del doppiaggio su Linux, con video di esempio.</sub>
</p>

Apri **Doppia un video** dal pannello nella barra delle applicazioni su Windows, dal pannello nella barra dei menu o dal menu File su Mac, dal menu dell'icona su Linux. Accetta un link (qualsiasi sito supportato da `yt-dlp`, senza accesso) o un file video e doppia in italiano, inglese, spagnolo, francese, tedesco o portoghese. Riconosce da solo la lingua del video: 25 lingue europee, giapponese, coreano, cinese e cantonese, più thailandese, vietnamita, indonesiano, malese, hindi, filippino, arabo, persiano, turco e macedone, provate meno. Il primo video in una di quelle non europee scarica circa 2,7 GB in più.

1. Le voci vengono separate da musica ed effetti.
2. Ogni battuta viene trascritta, abbinata a chi la dice e misurata sul suono reale della voce, pause comprese. Urla e risate senza parole tengono la voce originale.
3. L'LLM locale scrive traduzioni pensate per durare quanto la battuta originale e Katydid sceglie quella che ci sta meglio.
4. Qwen3-TTS clona dal video la voce di ogni persona e recita la battuta. Katydid tiene la prova che è chiara, somiglia di più alla persona originale, con lo stesso tono, e sta nei tempi; una battuta troppo lunga viene riscritta, e una di almeno otto parole che finirebbe troppo presto viene detta con più parole, se un controllo trova lo stesso significato. Poi Chatterbox avvicina la voce della prova scelta a quella originale, e quella versione resta solo se è davvero più vicina e altrettanto chiara.
5. Ogni frase parte dove parte quella originale, una più corta resta a velocità naturale e fa le pause dove le fa chi parla, e le nuove voci vengono mixate con la musica originale in una cartella `Katydid` tra i tuoi video.

Il file è un **MP4**, se non scegli altro: si apre su iPhone, iPad, TV e quasi tutti i dispositivi. Un video in un formato che questi non leggono (VP9, AV1, H.264 a 10 bit) viene convertito, e il salvataggio dura di più. **MKV** non tocca mai l'immagine né l'audio originale, ma su iPhone e iPad serve un'app come VLC. Entrambi contengono l'audio doppiato, quello originale e i due sottotitoli, che all'inizio sono spenti.

**Rapida** fa una traduzione e una prova per battuta, **Bilanciata** confronta diverse traduzioni e fino a tre prove, **Cinema** fa fino a sei prove e usa una separazione delle voci più pulita. Una battuta viene recitata di nuovo solo quando è probabile che un'altra prova suoni meglio. Senza scheda grafica le voci sono lente: conta circa cinque secondi per ogni secondo di parlato, per ogni prova. Un film è pensato per la notte: Katydid tiene sveglio il computer mentre doppia, riprova da solo se qualcosa si inceppa e dopo otto ore di lavoro smette di fare prove in più. Tieni il portatile collegato alla corrente e aperto, e lascia circa 5 GB liberi per un film di due ore. Tutto si può mettere in pausa, riprende da dove era rimasto e aspetta mentre c'è una riunione. Doppia solo video che hai il diritto di usare; i metadati del file dicono che il doppiaggio è fatto con l'AI.

| Componente | Uso | Licenza |
|---|---|---|
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) e [Deno](https://github.com/denoland/deno) | Scaricare un link | Unlicense, MIT |
| [FFmpeg](https://ffmpeg.org) | Leggere e scrivere i file video (scaricato, eseguito come programma separato) | GPL-3.0 |
| [Spleeter](https://github.com/deezer/spleeter), UVR MDX-Net | Separare le voci dalla musica | MIT |
| [Whisper tiny](https://github.com/openai/whisper) | Riconoscere la lingua | MIT |
| [Qwen3-ASR 1.7B](https://huggingface.co/Qwen/Qwen3-ASR-1.7B) | Trascrivere le lingue asiatiche e le altre non europee (scaricato solo quando serve) | Apache-2.0 |
| [SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice) | Trovare il momento esatto delle parole in giapponese, coreano, cinese e cantonese (scaricato solo quando serve) | FunASR Model License |
| [WeSpeaker](https://github.com/wenet-e2e/wespeaker) ResNet34-LM | Riconoscere chi parla | CC BY 4.0 |
| [Qwen3-TTS](https://github.com/QwenLM/Qwen3-TTS) 1.7B | Voci clonate (1,7 GB) | Apache 2.0 |
| Conversione della voce di [Chatterbox](https://github.com/resemble-ai/chatterbox), [versione ONNX](https://huggingface.co/onnx-community/chatterbox-multilingual-ONNX) | Avvicinare ogni voce doppiata a quella originale (1,1 GB) | MIT |

---

## Funzionalità principali

- **Funziona con qualunque sorgente audio**: Zoom, Microsoft Teams, Google Meet, Discord, Slack, Webex, YouTube, Twitch, podcast e file audio/video locali — senza alcun bot visibile agli altri partecipanti.
- **Sottotitoli bilingue e note live**: finestra note flottante discreta (nascosta nella condivisione schermo su Windows e macOS) con riepilogo in diretta, argomenti, decisioni e attività da fare.
- **Interpretariato vocale simultaneo**: tieni premuto il tasto per parlare (`Ctrl` destro su Windows, `⌥` destro su macOS) e parla nella tua lingua — i partecipanti ascoltano la traduzione tramite il microfono virtuale.
- **Separazione interlocutori sul dispositivo**: modello di impronta vocale WeSpeaker ResNet34-LM incluso in locale, senza inviare audio a server esterni.
- **Archivio bilingue ed esportazione**: clicca su qualsiasi riga per riascoltare quel punto esatto della registrazione, correggi termini tecnici su tutta la sessione ed esporta in Markdown, Word, SRT o direttamente in un vault Obsidian.

---

## Profili Hardware 1-Click e Stack AI Locale

<p align="center">
  <img src="docs/screenshot-local-ai.png" width="800" alt="Impostazioni AI locale zero-config di Katydid con auto-rilevamento hardware, 3 profili hardware 1-Click, gestione dinamica Anti-Swap e interruttore offline">
</p>

| Profilo | Hardware Consigliato | Trascrizione Vocale (STT) | Traduzione & Note (LLM) | RAM Stimata | Ottimizzazioni Pre-configurate |
|---|---|---|---|---|---|
| **Leggero** (`light`) | Solo CPU / 8 GB RAM | **NVIDIA Parakeet TDT 0.6B v3** (INT8) | **Gemma 4 E2B** (`Q4_K_M`) | ~4,5 GB | `ctx 8192`, Flash Attention, VAD, `thinking: off` |
| **Bilanciato** (`balanced`) | GPU 8 GB / Apple Silicon | **Whisper Large v3 Turbo** (`Q5_0`) | **Qwen 3.5 4B** (`Q4_K_M`) | ~4,2 GB | `ctx 8192`, offload GPU completo, Flash Attention, VAD |
| **Qualità Alta** (`high`) | GPU Dedicata 12 GB+ | **Whisper Large v3 Turbo** (`Q8_0`) | **Qwen 3.5 9B** (`Q4_K_M`) | ~7,8 GB | `ctx 8192`, offload GPU completo, Flash Attention, VAD |

Nel manifest sono inoltre pre-configurati **Gemma 4 E4B** (`Q4_K_M`), **Ministral 3 3B** e **8B** (`Q4_K_M`) e **Kokoro 82M Multilingual TTS** (`kokoro-multi-lang-v1_0`, voci naturali 24 kHz in italiano, inglese, spagnolo, francese, portoghese, giapponese e cinese tramite `sherpa-onnx-offline-tts`). Il tedesco usa voci Piper e il coreano una voce Mimic3. Tutti i pesi e i runtime (`llama.cpp`, `whisper.cpp`, `sherpa-onnx`) vengono scaricati automaticamente da Hugging Face e GitHub Releases con supporto resume e barra di avanzamento. Ogni download viene verificato con uno SHA-256 prima dell'uso: quello fissato nel manifest, l'ETag di Hugging Face o il digest che GitHub pubblica per il file della release (o il file `.sha256` della release). Un runtime il cui hash non si può verificare non viene installato. Il manifest scaricato all'avvio può aggiornare i modelli da Hugging Face e GitHub Releases, ma mai i runtime.

> **Vuoi comunque usare un servizio cloud o in rete locale?** In **Impostazioni › Servizio AI** puoi passare in qualsiasi momento a Ling, OpenRouter, ZenMux, OpenAI o qualsiasi server LAN compatibile OpenAI.

---

## Cosa va online

In modalità locale (**Impostazioni › Servizio AI › Katydid AI locale** con **Modalità 100% locale offline** attiva, come da impostazione predefinita), trascrizione, traduzione, note e voci girano sul tuo computer tramite il sidecar su `127.0.0.1`. Katydid si collega comunque a Internet in questi casi:

- **Download dei modelli**: quando scegli un profilo, il sidecar scarica modelli e runtime (`llama.cpp`, `whisper.cpp`, `sherpa-onnx`) da Hugging Face e GitHub Releases. Dopo funzionano offline. Se il `llama.cpp` installato non sa usare la tua scheda grafica, il sidecar scarica da GitHub quello adatto (circa 40 MB) quando si avvia.
- **Doppiaggio**: la prima volta che doppi un video, il sidecar scarica i componenti per il doppiaggio da Hugging Face e GitHub Releases. Per un link, `yt-dlp` contatta il sito del video dal tuo computer e il sidecar controlla su GitHub una volta al giorno se c'è una versione più recente di `yt-dlp`. Trascrizione, traduzione e voci girano sul tuo computer.
- **Sottotitoli da un link**: gli stessi download del doppiaggio, senza le voci: `yt-dlp` prende l'audio del video dal suo sito. L'audio del computer viene confrontato solo sul tuo computer.
- **Manifest dei modelli**: a ogni avvio il sidecar scarica `sidecar/models-manifest.json` dal ramo `main` di questo repository su GitHub.
- **Controllo aggiornamenti**: le app chiedono all'API di GitHub se ci sono nuove versioni di Katydid all'avvio e ogni qualche ora. Non viene inviato né audio né testo. Per ora non c'è un interruttore per disattivarlo.
- **Azioni che avvii tu**: condividere il link di una riunione la carica sul server di condivisione (ancora quello di Cicada, `cicada.indaloop.app`); configurare il microfono virtuale scarica VB-Cable o BlackHole; i link nell'app si aprono nel browser.
- **Su Mac**, macOS può scaricare da Apple i file di lingua per il riconoscimento vocale o la traduzione la prima volta che una lingua viene usata.

Se disattivi l'interruttore offline, le frasi ancora incomplete e quelle che il modello locale non riesce a tradurre vanno a Google Traduttore (`translate.googleapis.com`). Se scegli un altro servizio AI (Ling, OpenRouter, ZenMux, OpenAI o un tuo server), audio e testo vanno a quel servizio.

---

## Architettura

Katydid separa tutta la logica AI dai client nativi tramite un unico eseguibile sidecar in Rust che gira silenziosamente in background su `http://127.0.0.1:18765`, esponendo endpoint compatibili OpenAI (`/v1/audio/transcriptions`, `/v1/chat/completions` e `/v1/audio/speech`) oltre alle API di gestione ciclo di vita (`/v1/katydid/*`).

```mermaid
flowchart LR
    UI["Client Nativo<br/>Windows WPF · macOS SwiftUI · Linux GTK"] -->|Avvio silenzioso & ciclo di vita| SC["katydid-sidecar (Rust)<br/>127.0.0.1:18765"]
    SC -->|Auto-rilevamento Hardware<br/>CUDA / Metal / Vulkan / AVX2| GUARD["Guardia Anti-Swap<br/>Carica in call · Rilascia a fine call"]
    SC -->|VAD + /v1/audio/transcriptions| STT["Motore STT<br/>Parakeet TDT 0.6B v3 / whisper.cpp"]
    SC -->|/v1/chat/completions| LLM["Motore LLM<br/>llama.cpp (Qwen 3.5 / Gemma 4 / Ministral 3)"]
    SC -->|/v1/audio/speech| TTS["Motore TTS Nativo<br/>Kokoro-82M / Piper / Mimic3 (sherpa-onnx)"]
    SC -->|Download al primo uso| HF["Hugging Face & GitHub Releases<br/>+ models-manifest.json"]
```

---

## Compilare da sorgente

### Prerequisiti
- **Toolchain Rust** (`cargo`) — per compilare `katydid-sidecar`
- **Windows**: `.NET 10 SDK` (`dotnet`)
- **macOS**: Xcode Command Line Tools (`swift`)
- **Linux**: Python 3 + GTK 3 (`PyGObject`), PipeWire/PulseAudio

### 1. Compila il Sidecar Rust

```bash
cargo build --release --manifest-path sidecar/Cargo.toml
cargo test --manifest-path sidecar/Cargo.toml
```

### 2. Avvia su Windows (Git Bash)

```bash
dotnet build windows/src/Katydid/Katydid.csproj
KATYDID_DEV=1 ./windows/src/Katydid/bin/Debug/net10.0-windows10.0.19041.0/win-x64/Katydid.exe &
```

> `katydid-sidecar.exe` viene copiato automaticamente accanto a `Katydid.exe` e incorporato nell'installer single-file, così all'utente finale basta un solo eseguibile.

Per eseguire la suite di test Windows:

```bash
dotnet run --project windows/tests/Katydid.Tests/Katydid.Tests.csproj
```

### 3. Compila su macOS

```bash
scripts/build.sh
open build/Katydid.app
```

### 4. Compila su Linux

```bash
linux/scripts/build.sh
```

---

## Struttura del progetto

| Percorso | Descrizione |
|---|---|
| [`sidecar/`](sidecar/) | Sidecar cross-platform in Rust (`katydid-sidecar`), rilevamento hardware, VAD, downloader, worker manager e [`models-manifest.json`](sidecar/models-manifest.json) |
| [`windows/`](windows/) | Client nativo Windows WPF, installer single-file con setup guidato VB-Cable e test automatici |
| [`Sources/Katydid/`](Sources/Katydid/) | Client nativo macOS SwiftUI e core Swift condiviso |
| [`linux/`](linux/) | Client nativo Linux GTK 3 e integrazione microfono virtuale PipeWire/PulseAudio |
| [`android/`](android/) | Versione Android di Cicada, ancora senza l'AI locale |
| [`ios/`](ios/) | Versione iOS di Cicada, ancora senza l'AI locale |
| [`Resources/`](Resources/) | Tabelle di localizzazione `.lproj` condivise (`it`, `en`, `zh-Hans`, `ja`, `ko`) |

---

## Crediti e Licenza

Katydid è rilasciato sotto **[Licenza Apache-2.0](LICENSE)**.

- Fork di [wquguru/cicada](https://github.com/wquguru/cicada) (Apache-2.0).
- Inferenza locale basata su [llama.cpp](https://github.com/ggml-org/llama.cpp), [whisper.cpp](https://github.com/ggml-org/whisper.cpp) e [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (NVIDIA Parakeet TDT).
- Modello impronte vocali integrato: [WeSpeaker](https://github.com/wenet-e2e/wespeaker) ResNet34-LM (CC BY 4.0).
- I driver audio virtuali (**VB-Cable** su Windows, **BlackHole 2ch** su macOS) non vengono mai inclusi nel repository o negli installer: vengono scaricati dalle fonti ufficiali solo su richiesta dell'utente e verificati tramite checksum SHA-256.
