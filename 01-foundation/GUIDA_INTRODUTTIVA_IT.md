# Guida introduttiva a JARVIS

**Versione:** 0.3.0 — progetto non implementato

## Documenti di riferimento

[README](../README.md) · [ARCHITECTURE](../02-architecture/ARCHITECTURE.md) · [ROADMAP](../09-engineering/ROADMAP.md) · [AGENTS](../AGENTS.md)

JARVIS è un progetto personale, privato e da realizzare completamente da zero. Il Core Rust è unico e autorevole; macOS e Windows avranno interfacce native distinte. NVIDIA NIM sarà il provider principale, con inferenza locale per attività semplici, memoria privata e strumenti autorizzati. La crittografia del trasporto non rende i prompt invisibili al provider: i dati sensibili devono essere minimizzati o elaborati localmente.

## Come iniziare
Apri la cartella `jarvis` in un ambiente di sviluppo. Leggi `README.md`, `AGENTS.md`, la visione, l'architettura e la roadmap. Affida a Codex o Claude Code soltanto M00, richiedendo evidenze di test. Non avviare lo sviluppo simultaneo di tutti i motori. Configura le credenziali soltanto nel sistema di segreti locale; non inserirle nei documenti, nei prompt o nel repository.

## Risultato atteso
Ogni milestone produce un incremento verificabile. Il primo assistente operativo deve conversare realmente, conservare informazioni autorizzate, usare strumenti controllati e segnalare gli errori. Le attività autonome, i connettori esterni e il rendering 3D avanzato arrivano progressivamente. Se una funzione non è ancora implementata, deve risultare indisponibile, non simulata.

## Controllo
L'utente può revocare permessi, sospendere l'autonomia, interrompere operazioni, consultare la memoria e disconnettere i servizi. Le azioni già completate su servizi esterni non sono necessariamente reversibili. Le versioni dei framework e i target prestazionali saranno convalidati su hardware reale.

## Interazione vocale e Google

JARVIS nasce voice-first: pronuncia “Hey Jarvis” con il servizio locale attivo, parla e ricevi una risposta vocale. La chat resta disponibile come fallback. Le dashboard native sono distinte e mostrano lo stato reale. Nelle integrazioni Google importa il JSON OAuth Desktop, scegli i permessi e accedi tramite browser; vengono attivate soltanto le capacità autorizzate e verificate, senza riavvio.

## Tracciabilità

Decisione Q48.

## Novità 0.3.0
JARVIS mantiene il filo del discorso tra voce, chat, macOS e Windows, anche dopo un riavvio. Nessun servizio a pagamento obbligatorio: Claude è opzionale, disattivato di default e vincolato a budget. STT e TTS locali gratuiti, con voce originale ispirata allo stile cinematografico. AI Analytics distingue costi reali, calcolati e ipotetici equivalenti Claude. Le dashboard native hanno specifiche visive più dettagliate. Quote gratuite, licenze vocali, qualità e prestazioni richiedono verifica; hardware ed energia non sono gratuiti.
