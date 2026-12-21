# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## État du dépôt

Le cahier des charges `CAHIER-DES-CHARGES.md` (v0.3) est **validé depuis le 2026-12-19** et reste la source de vérité ; le relire avant toute proposition. Pile retenue : Rust, matrix-rust-sdk, ratatui (+ ratatui-image). Jalon 1 en cours : maquette fictive dans Rex (moteur factice, deux salons fictifs, sans serveur ni compte).

**Règles** : aucun changement du serveur Matrix sans décision explicite. Le compte de production est utilisé au quotidien depuis le 2026-12-21 (connexion MAS, chiffrement et récupération validés), sans `/admin`. Les essais se font sur la maquette (`--demo`, configuration et socket isolées) : ne jamais envoyer, supprimer, couper ou créer quoi que ce soit sur le vrai compte pour tester. Commits directement sur `main` tant que l'utilisateur est seul contributeur ; passer aux branches et pull requests si d'autres contributeurs arrivent.

Dépôt : `CookiGram/maTrUIx` sur GitHub (public). Les chemins locaux et le service du Trousseau gardent le nom `matrix-terminal-client` : ne pas les renommer, la session et la base seraient perdues.

README en deux langues : `README.md` (anglais, page d'accueil GitHub) et `README.fr.md` (français) ; les tenir à jour ensemble.

## Commandes

Rust est géré par rustup (Homebrew, keg-only : `/opt/homebrew/opt/rustup/bin` dans le `PATH`) ; la version est épinglée par `rust-toolchain.toml`.

```sh
cargo build                                   # tout l'espace de travail
cargo test                                    # tous les tests
cargo test -p engine une_reponse_tardive      # un test (filtre sur le nom)
cargo clippy --all-targets -- -D warnings     # lint, doit être propre
# La CI GitHub (.github/workflows/ci.yml, macOS) rejoue fmt --check, clippy et test à chaque envoi.
cargo fmt --all                               # formatage
cargo run -p tui                              # maquette du jalon 1
cargo run -p tui -- --open 'room/!salon-a:fictif/thread/$ev2'   # ouvrir une cible
```

**Tester l'interface sans déranger l'utilisateur** (depuis un onglet Rex) : lancer la maquette dans un bloc Rex en arrière-plan, la piloter et lire l'écran :

```sh
R="$REX_BIN_DIR/rex"
"$R" run --focus=false --label maquette-test --shell=none -- "$PWD/target/debug/matruix"
"$R" send-key -b maquette-test tab f5 n        # touches
"$R" send -b maquette-test "texte"             # texte exact (accents)
"$R" capture -b maquette-test --trim           # écran
"$R" send-key -b maquette-test q               # quitter (ferme la fenêtre)
# Tester l'assistant sans toucher à la vraie configuration ni à la fenêtre principale :
# "$R" run … -- /usr/bin/env MX_CONFIG=<dossier>/config.toml MX_ENGINE_SOCKET=<dossier>/engine.sock "$PWD/target/debug/matruix"
```

`o` / `O` dans la maquette créent de vraies fenêtres Rex et prennent le focus : rendre le focus à la fenêtre de l'utilisateur ensuite (`"$R" focus <window_id>`).

## Architecture du code

- `crates/engine` : état (salons, fils, lu/non-lu par salon et par fil, brouillons par cible) et adresses `room/<id>[/thread/<id>]`. Aucune notion de terminal ni de Rex. `demo.rs` fournit les données fictives du jalon 1. Toute vue passe par `Command` (`SetDraft`, `Send`, `MarkRead`) appliquée par `Engine::apply` ; `revision()` augmente à chaque changement. L'état est sérialisable (serde).
- `crates/config` : fichier de configuration TOML (`$MX_CONFIG`, sinon `~/.config/matrix-terminal-client/config.toml`, dossier 0700, fichier 0600) : serveur, homeserver, émetteur MAS, page publique du client. Aucun secret dedans (la session ira dans le Trousseau).
- `crates/session` : seul endroit qui parle au serveur Matrix (matrix-sdk 0.21) : découverte (assistant), connexion OAuth 2.0 via MAS dans le navigateur (retour sur un serveur local `127.0.0.1`, aucun mot de passe), session et phrase secrète de la base locale dans le Trousseau macOS (service `matrix-terminal-client`), lues et écrites par `/usr/bin/security` (signé par Apple : pas de nouvelle demande d’accès à chaque recompilation ; secret passé par l’entrée standard, en hexadécimal), base du SDK dans `~/Library/Application Support/matrix-terminal-client/store`. `start()` tourne dans le moteur partagé : affiche d'abord les messages du cache d'événements du SDK (sur disque, complété jusqu'à 60 messages par salon) marqués lus, puis rattrape depuis le dernier jeton de synchronisation (messages arrivés entre-temps : non lus), puis synchronise en continu et transmet les envois. Jetons MAS renouvelés automatiquement (`handle_refresh_tokens`, session réécrite dans le Trousseau). Avatars : vignettes téléchargées dans `~/Library/Caches/matrix-terminal-client/avatars` (fichiers sans extension, format reconnu au contenu). Chiffrement : `V` saisit la clé de récupération d'Element (`Command::Recover`, type `Secret` jamais affiché ni gardé) ; elle vérifie l'appareil et rouvre la sauvegarde des clés, puis les historiques sont rechargés déchiffrés. Vérification par emoji : Tab dans la fenêtre de `V` (`Command::VerifyStart`) ou demande lancée depuis Element (mes propres sessions seulement) ; état partagé `Engine::verify` (`Verify`), une seule vérification à la fois (`FLOW` dans session). Brouillons rangés dans la base du SDK (`save_composer_draft`, chiffrée) à chaque `SetDraft`, relus au premier chargement sans écraser un brouillon en cours. Invitations (`Room.invite`, `AcceptInvite`/`DeclineInvite`), alertes coupées par salon (`SetMuted`, règle Matrix « muet » partagée avec Element), membres (`Room.members`) et message direct (`Room.direct`, `OpenDirect` : `create_dm` si absent), réponses citées (`Message.reply_to`, `SendReply`). Historique plus ancien : `Command::LoadOlder` quand la vue est en haut (`App::request_older`), une page du cache d'événements insérée en tête par `Engine::prepend_history` (déjà lue) ; `App::follow_history` décale sélection et ancres. Modifications, réactions et suppressions appliquées au moteur (`decode` → `Decoded`). Accusés de lecture : envoyés pour chaque `MarkRead` (fil « main » ou fil Matrix), lus au chargement et à chaque synchro (`apply_receipts`) ; sans accusé connu au chargement, tout est lu. Mentions (mentions explicites, sinon identifiant ou nom dans le texte) : alerte macOS décidée dans le moteur, une par message, jamais le texte (`tui/src/notify.rs`, osascript avec arguments) ; état Rex « bloqué » tant qu'une mention n'est pas lue. Espaces : filtre de la liste (`e`), sous-espaces compris. Modifier (`e` dans la conversation, ses messages seulement) et supprimer (`Suppr` ; message d'un autre seulement si `Room::moderator`, calculé depuis les niveaux de pouvoir) ; chaque suppression d'un message d'autrui est notée dans `~/Library/Application Support/matrix-terminal-client/moderation.log` (0600, sans contenu). Pièces jointes : `Message::attachment` (source Matrix en JSON) ; aperçus d'images (vignette 640 px) dans `~/Library/Caches/matrix-terminal-client/previews`, placés par `Timeline::images` ; `a` envoie un fichier (`Command::SendFile`, chemin glissé ou capture du presse-papiers enregistrée dans `outbox/` par `tui/src/clipboard.rs`), `d` télécharge dans `~/Downloads` sans écraser puis ouvre. Compilation longue la première fois (~2 min).
- Mode réel / maquette : avec un compte dans la configuration (`[account]`), fenêtres et moteur utilisent la socket `live.sock` et le moteur tient la session Matrix ; sinon `engine.sock` et la maquette fictive. Le moteur reçoit le chemin de sa socket : `matruix --engine-server <socket>`.
- `crates/tui/src/wizard.rs` : assistant de première connexion (fichier de configuration absent), puis écran de connexion SSO (pas encore de compte dans le fichier). Supprimer le fichier relance tout ; retirer `[account]` relance seulement la connexion.
- `crates/link` : moteur partagé. Un seul processus (`matruix --engine-server`, lancé par la première fenêtre, dans son propre groupe de processus) détient le moteur ; chaque fenêtre en est client par une socket Unix (dossier 0700, socket 0600, `$MX_ENGINE_SOCKET` pour la déplacer). Lignes JSON : `Request { seq, action }` vers le moteur, `Update { ack, engine }` (état complet) vers les fenêtres. Une fenêtre applique ses commandes tout de suite et n'adopte un état que si `ack` couvre toutes ses requêtes. Le moteur s'arrête 3 s après la dernière fenêtre en maquette, 10 min en mode réel (il continue de synchroniser ; après une recompilation du moteur, l'arrêter : `pkill -f 'matruix --engine-server'`) ; s'il ne démarre pas, la fenêtre garde un moteur local.
- Appels : `Room.video` (MSC3417 ou `io.element.video`) et `Room.call` (participants MatrixRTC, `active_room_call_participants`), posés par `upsert_room` via `Engine::set_call`. `C` / clic droit (`App::join_call`) ouvre `[call] url` de la configuration (`config::Call::link`, `{room}` encodé) ; sans réglage, aucun service tiers : on explique. L'essai `element://vector/webapp/#/room/{room}` (Element Desktop) n'a pas marché : en attente d'un Element Web sur le serveur. Une adresse non Web part par `/usr/bin/open`, pas par `rex open`. La maquette a un appel fictif dans le salon A.
- `crates/polish` : Relire / Réécrire (`Ctrl+R` / `Ctrl+E` dans le champ de rédaction, `App::start_assist`, état `Assist`). Pont Swift (`swift/polish.swift`, compilé en bibliothèque statique par `build.rs` avec `xcrun swiftc` ; `cfg(polish)` absent si la compilation échoue, et la fonction répond alors « indisponible ») vers Foundation Models : `SystemLanguageModel`, `LanguageModelSession`, schéma de sortie construit à la main (pas de macro `@Generable` : elles demandent Xcode), échantillonnage `greedy`. Appel bloquant dans un fil, résultat par `Wake::Assist`. Proposition affichée avant tout changement ; rien n'est remplacé si le brouillon a changé ; désactivé si `SSH_*` est défini. `crates/tui/build.rs` ajoute `-rpath /usr/lib/swift`. Essai réel : `cargo test -p polish -- --ignored --nocapture` (brouillons fictifs).
- `crates/rex-adapter` : seul endroit qui connaît Rex (nom de fenêtre `mx:<adresse>`, ouverture qui sélectionne la fenêtre existante). Appelle `$REX_BIN_DIR/rex`, jamais `rex` du `PATH`. `resume.rs` : reprise après redémarrage (`OSC 7577`, spécification Program Resume 0.6, vecteurs de test de la spécification) ; `main.rs` lit puis retire `OSC7577_TOKEN` de l'environnement au démarrage. `status.rs` : état de la fenêtre pour Rex (`OSC 7501`, Program Status 0.4 : titre et message en base64), envoyé après un rendu seulement s'il change.
- `crates/tui` : interface ratatui. Le style de la conversation est au choix (`TimelineStyle`) : `cards.rs` met la conversation en lignes dans chacun des trois styles (cartes, bulles, flux aéré ; `S` pour changer, `[display] style` dans la configuration) ; `ui.rs` dessine le cadre commun et place les avatars. Couleurs : `theme.rs`, palettes choisies à l'exécution (`theme::accent()`…, `T` pour changer, `[display] theme` dans la configuration) ; `format.rs` met en forme le Markdown des messages. `avatars.rs` : images fictives intégrées (`assets/avatars`), protocole détecté par ratatui-image (kitty dans Rex ; la fonction `chafa` est désactivée). `app.rs` = état propre à la vue (sélection, fils dépliés, défilement ancré sur la ligne du haut pour que rien ne bouge quand le contenu change ailleurs) ; `ui.rs` = calcul du défilement ; `main.rs` = boucle sans minuterie (on ne redessine qu'après un événement, pour ne pas déclencher l'avertissement « contenu non vu » de Rex ; seule exception, l'écran d'ouverture).
- Souris : clic gauche (`App::click`), molette, clic droit (`App::right_click`) qui ouvre un menu contextuel (`Menu`, `MenuAction`, placé par `Menu::area` ; survol et clic gérés dans la boucle). Les entrées n'appellent que les actions du clavier. Essai dans Rex : envoyer la séquence SGR (`"$R" send -b X "$(printf '\033[<2;COL;LIGNEM')"`).
- Lu/non-lu : est lu ce qui a été affiché (`App::mark_visible` après chaque rendu) ; un fil replié reste non lu. Les messages lus pendant la visite gardent la marque « nouveau » jusqu'au changement de salon.
- Onglet ouvert avec `--open` (`App::pinned`) : la conversation seule en plein écran, sans liste des salons ; pour un fil, le message parent et son fil seulement. `m` revient à la fenêtre principale, qui note son bloc Rex (`REX_BLOCK`) dans `main-block` à côté de la socket ; à défaut, une fenêtre `mx:main` est ouverte.
- `splash.rs` : écran d'ouverture de la fenêtre principale. Le cochon s'affiche dès le lancement, la connexion au moteur et les images se préparent derrière, puis une pluie à la Matrix l'efface en révélant l'interface déjà dessinée (~1 s, toute touche l'écourte). Seule animation, donc seule exception à la règle « pas de minuterie ».
- Démarrage : toute question au terminal (protocole d'image, protocole clavier) se pose **avant** de lancer le fil qui lit les touches ; sinon ce fil garde la lecture et la question attend 2 s, écran figé.
- Boucle de `main.rs` : touches et souris (fil dédié) et états du moteur arrivent sur un même canal ; toujours aucune minuterie.

## Produit visé (résumé)

Client Matrix convivial, aussi fluide au clavier qu'à la souris, mono-serveur (Synapse + MAS) et mono-compte. **V1 : un seul utilisateur, dans Rex uniquement** (aucun autre terminal pris en charge). **V2 : vue Web qui reproduit ce qui se passe dans Rex** (autre vue du même moteur), puis éventuellement un client lourd qui l'enveloppe. Ce n'est pas un client terminal façon iamb. Fils intercalés qui restent à leur place, lu/non-lu par fil, onglets par salon et par fil, administration par commandes `/admin` (API Admin MAS pour les comptes, Synapse pour salons/médias/signalements, élévation à la demande). Voir le cahier des charges pour le détail.

## Contraintes d'architecture déjà posées

- **Moteur local** (modules : moteur, décision des alertes, affichage des alertes, routeur « ouvrir <adresse> », adaptateur Rex) : il détient l'unique session Matrix et fait une seule synchronisation ; chaque fenêtre Rex est un processus client, joint en V1 par une socket Unix 0600 (aucune écoute réseau ; API HTTP loopback seulement en V2 avec la vue Web). Le moteur ne connaît ni Rex ni le terminal, pour que la vue Web V2 soit un simple client de plus. En découlent la cohérence des brouillons et des non-lus entre les vues, une position de lecture propre à chaque vue et une seule notification par mention, même si le salon est ouvert dans deux vues.
- Tout ce qui est propre à Rex (onglets, état, reprise, notifications, `rex open` pour MAS et Element Call) passe par un seul module d'adaptation ; **aucune dépendance à Rex pour le protocole Matrix**.
- **Piège Rex** : sur ce poste, `/opt/homebrew/bin/rex` est (R)?ex, un outil de déploiement Perl, qui masque la CLI du terminal Rex dans le PATH. Appeler `"$REX_BIN_DIR/rex"` (variable définie dans les onglets Rex). Commandes utiles : `window new <nom>`, `window ls --json`, `focus <nom>`, `run`, `open <url>`, `block types`.
- Pas d'Electron.
- Réutiliser un SDK Matrix maintenu ; ne pas implémenter de chiffrement soi-même.
- Les fils sont des fils Matrix standard (interopérables avec Element), affichés en ligne sous le message parent, sans volet latéral, et sans voler la position de défilement.
- Authentification OAuth 2.0 via MAS dans le navigateur système, retour en loopback ; ne pas modifier le serveur.
- Sécurité : protéger les données locales, ne jamais journaliser de secrets ni de contenu de message, ne rien synchroniser vers un autre hôte par défaut, ne pas mettre le texte des messages dans l'aperçu des notifications.
- Cible : macOS d'abord, parité Linux seulement après essai.

## Hors périmètre initial

Multi-serveur, audio/vidéo intégrés au client (les salles vidéo s'ouvrent seulement dans le navigateur, via l'instance Element Call du serveur), vue Web et client lourd (V2), autres terminaux que Rex, applis mobiles, administration serveur destructive, exécution distante, moteur graphique dédié. En V1, l'administration se limite à la modération de salon et à la lecture côté serveur.
