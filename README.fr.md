<p align="center"><img src="assets/demo/demarrage.gif" alt="Démarrage dans Rex : le logo est effacé par une pluie de caractères qui révèle l’interface, avec ses vrais avatars"></p>

# maTrUIx

[English](README.md) · **Français**

Matrix, TUI, UI… et une truie.

Client [Matrix](https://matrix.org) pour le terminal [Rex](https://terminaltrove.com/terminals/rex-terminal/), aussi agréable au clavier qu’à la souris : avatars et images dans le terminal, fils de discussion qui restent à leur place sous leur message, un salon ou un fil par onglet Rex. La connexion et les salles vidéo s’ouvrent dans le navigateur.

> **Projet en cours de développement.** La V1 vise un seul utilisateur, dans Rex uniquement, sur un serveur Synapse avec authentification MAS (OAuth 2.0). Une vue Web, autre vue du même moteur, est prévue en V2. Tout est décrit dans le [cahier des charges](CAHIER-DES-CHARGES.md).

<p align="center"><img src="assets/demo/fils.gif" alt="Démonstration : un fil déplié sous son message, réponse sur place, réaction, aide des raccourcis"></p>

<p align="center"><img src="assets/demo/themes.gif" width="640" alt="Démonstration : thèmes de couleurs et styles de conversation"></p>

*Maquette fictive (`--demo`). L’animation en tête de page est filmée dans Rex ; les deux ci-dessus viennent de [VHS](https://github.com/charmbracelet/vhs), dont le terminal n’affiche pas les images (avatars en gros pixels).*

## Ce qui fonctionne

- **Première connexion guidée** : l’assistant interroge le serveur (homeserver, MAS, synchronisation simplifiée), puis la connexion se fait par ton SSO dans le navigateur. Le client ne voit jamais de mot de passe.
- **Tes vrais salons** : historique récent, nouveaux messages en direct, envoi dans un salon ou dans un fil (fils Matrix standard, compatibles Element).
- **Conversations** : avatars du serveur (initiales à défaut), tri par dernière activité ou alphabétique, recherche par nom, filtre par espace.
- **Messages** : modifications, réactions et suppressions affichées ; messages chiffrés lisibles après vérification de l’appareil par la clé de récupération d’Element.
- **Thèmes de couleurs** : six palettes au choix (`T`), dont Catppuccin, Tokyo Night, Nord, Gruvbox et Dracula (couleurs reprises de leurs palettes publiées, sous licence MIT).
- **Historique** : remonter en haut de la conversation charge les messages plus anciens ; séparateurs de jours (« Hier », « Lundi 14 décembre »).
- **Brouillons** partagés entre les fenêtres et gardés dans la base locale chiffrée : ils survivent à un redémarrage.
- **Résiste aux coupures** : maTrUIx se reconnecte tout seul. Un message reste « en attente » jusqu’à l’accord du serveur et repart après une coupure, sans doublon ; si le serveur le refuse, tu peux le renvoyer ou l’abandonner.
- **Invitations** : en tête de la liste (✉) ; Entrée accepte, `x` refuse.
- **Réponses citées** : la citation (« ↪ Alice : … ») s’affiche au-dessus de la réponse ; `R` répond en citant.
- **Appels et salons vidéo** : un appel en cours est signalé dans la liste (📞 et le nombre de participants) et dans le bandeau du salon, avec qui y est ; `C` (ou le clic droit sur le salon) le rejoint dans le navigateur, avec l’application d’appel du serveur réglée dans la configuration. Le client n’embarque ni audio ni vidéo, et n’utilise aucun service d’appel tiers par défaut.
- **Relire et réécrire** (`Ctrl+R`, `Ctrl+E` en écrivant) : le brouillon est corrigé ou reformulé par le modèle embarqué de macOS (Apple Intelligence, macOS 26 ou plus récent), sur le Mac, sans réseau ni clé. La proposition s’affiche d’abord : Entrée remplace le brouillon sans l’envoyer, Échap le garde. Désactivé dans une session distante (SSH). La réécriture, faite par un petit modèle, peut retirer une salutation ou ajouter un emoji : relis la proposition.
- **Mise en forme** : gras, italique, `code`, blocs de code, citations, listes et liens, à l’affichage comme à l’envoi (Markdown, comme dans Element).
- **Pièces jointes** : images affichées dans la conversation (aperçu), fichiers, envoi d’un fichier ou d’une capture copiée.
- **Modération du salon** : supprimer le message d’un autre quand mon niveau de pouvoir le permet (motif facultatif, journal local sans contenu).
- **Lu/non-lu partagé** avec les autres clients (accusés de lecture Matrix, par conversation et par fil).
- **Mentions** : signalées dans la conversation et la liste, alerte macOS pour une mention ou un message direct (sans le texte du message).
- **Fils intercalés** : un fil reste sous son message, se déplie sur place, et l’on y répond sans quitter la conversation. Lu/non-lu par fil, saut au prochain fil non lu.
- **Onglets Rex** : un salon ou un fil s’ouvre seul dans un onglet, en plein écran ; un seul onglet par cible ; reprise des onglets après un redémarrage de Rex ; état des non-lus signalé à Rex.
- **Un seul moteur partagé** entre toutes les fenêtres : mêmes brouillons, mêmes non-lus, une seule session Matrix.

**Pas encore** : commandes `/admin`.

## Prérequis

- macOS et le terminal **Rex** (les autres terminaux ne sont pas pris en charge).
- Rust, par [rustup](https://rustup.rs) ; la version est fixée par `rust-toolchain.toml`.
- Un serveur Matrix avec authentification **MAS** (Matrix Authentication Service).
- Facultatif, pour Relire et Réécrire : macOS 26 ou plus récent avec Apple Intelligence activé. Sans lui, le reste fonctionne.

## Lancer

Dans un onglet Rex :

```sh
git clone https://github.com/CookiGram/maTrUIx.git && cd maTrUIx
cargo build                 # la première compilation prend quelques minutes
target/debug/matruix
```

Au premier lancement, l’assistant demande le nom de ton serveur, puis ouvre la connexion dans le navigateur. Pour découvrir l’interface sans compte : `target/debug/matruix --demo` (deux salons fictifs).

### Installer pour l’usage quotidien

```sh
scripts/install.sh               # à relancer après chaque mise à jour
matruix                          # ensuite, depuis n’importe quel onglet Rex
```

Le script installe une version optimisée dans `~/.local/bin/matruix`, puis :
- **le moteur démarre à l’ouverture de session** (launchd) et reste actif sans fenêtre ouverte : les alertes de mention et de message direct arrivent même maTrUIx fermé ;
- **une petite application d’alertes**, `~/Applications/maTrUIx.app` : un clic sur une alerte ouvre le salon ou le fil dans un onglet Rex. À la première alerte, macOS demande l’autorisation : accepte-la, ou active maTrUIx dans Réglages Système › Notifications ;
- la règle de reprise de Rex (`~/.config/rex/init.lua`) pointe sur le programme installé.

`scripts/install.sh --uninstall` retire tout cela, sans toucher à ta session ni à tes données.

## Raccourcis

| Touche | Effet |
|---|---|
| `Tab` | passer de la liste des conversations à la conversation |
| `↑` `↓` | conversation ou message précédent / suivant |
| `/` | chercher : une conversation (depuis la liste) ou dans les messages (depuis la conversation, ↑↓ pour parcourir) |
| `s` | trier : dernière active en haut, ou alphabétique |
| `e` | espace suivant (filtre de la liste), puis toutes les conversations |
| `?` | tous les raccourcis |
| `y` | copier le texte du message choisi |
| `w` | membres du salon et leurs rôles ; Entrée ouvre (ou crée) un message direct ; `a` `m` `s` en fait un administrateur, un modérateur ou un simple membre, avec confirmation, si tu en as les droits |
| `t` | changer le sujet du salon (si tu en as les droits) |
| `C` | rejoindre l’appel du salon (ou entrer dans le salon vidéo) dans le navigateur |
| `M` | couper ou rétablir les alertes du salon (🔕, réglage partagé avec Element) |
| `S` | style de conversation suivant : cartes, bulles (les miennes à droite), flux aéré (gardé dans la configuration) |
| `T` | thème suivant : Bleu nuit, Catppuccin Mocha, Tokyo Night, Nord, Gruvbox, Dracula (gardé dans la configuration) |
| `V` | vérifier cet appareil : clé de récupération, ou Tab pour comparer des emoji avec Element |
| `Entrée` | ouvrir la conversation ; déplier ou replier un fil ; renvoyer un message « non envoyé » |
| `i` | écrire dans la conversation |
| `r` | répondre dans le fil du message choisi |
| `u` | ouvrir un lien du message choisi |
| `R` | répondre en citant le message choisi (hors fil, comme dans Element) |
| `+` | réagir au message choisi (1 à 8 : 👍 ❤️ 😂 😮 😢 🎉 ✅ 👀, ou un emoji tapé ou collé puis Entrée ; une 2e fois retire) |
| `e` | modifier mon message choisi |
| `Ctrl+R` / `Ctrl+E` | en écrivant : relire / réécrire le brouillon (Apple Intelligence, sur ce Mac) |
| `a` | joindre un fichier (glissé ou chemin tapé ; vide : image du presse-papiers) |
| `d` | enregistrer la pièce jointe choisie dans Téléchargements et l'ouvrir (demande d'abord pour un type de fichier qui pourrait lancer un programme) |
| `Suppr` | supprimer le message choisi (le mien ; celui d'un autre si je modère le salon) |
| `n` | aller au prochain fil non lu ; `b` pour revenir |
| `o` / `O` | ouvrir le salon / le fil dans un onglet Rex |
| `Ctrl+O` / `Ctrl+Maj+O` | même chose, sans quitter la fenêtre |
| `m` | depuis un onglet : revenir à la fenêtre principale |
| `q` | quitter |

**Raccourcis vim**, en plus des touches habituelles : `j` `k` (monter, descendre), `h` `l` (liste, conversation), `gg` `G` (début, fin), `Ctrl+u` `Ctrl+d` (demi-page), `Ctrl+b` `Ctrl+f` (page), `za` `zo` `zc` (fil), `zR` `zM` (déplier ou replier tous les fils), `x` (supprimer), `y` (copier) ; en écrivant, `Ctrl+w` et `Ctrl+u` effacent le mot et la ligne.

Un long fil s’ouvre sur ses dernières réponses (et toutes les non lues) : clique « voir les réponses précédentes », ou remonte avec `↑`, pour lire le début.

Un GIF s’anime quand son message est choisi et la fenêtre active, 30 secondes au plus ; sinon il reste une image fixe.

La souris fonctionne aussi : clic pour choisir, clic sur un lien pour l’ouvrir dans le navigateur, molette pour faire défiler, **clic droit** pour le menu de ce qui est dessous. Sur un message : déplier le fil, répondre, citer, réagir, copier, ouvrir le lien ou la pièce jointe, fil dans un onglet, modifier ou supprimer selon les droits. Sur un salon : ouvrir, onglet Rex, membres, couper les alertes, ou répondre à une invitation.

## Données locales

Les données locales gardent le nom d’origine du projet (`matrix-terminal-client`), pour ne pas perdre une session existante.

- **Configuration** : `~/.config/matrix-terminal-client/config.toml` (serveur, préférences ; aucun secret). Le supprimer relance l’assistant.
- **Session et clé de la base locale** : dans le Trousseau macOS (service `matrix-terminal-client`).
- **Base du SDK Matrix**, chiffrée : `~/Library/Application Support/matrix-terminal-client/store`.
- **Vignettes des avatars** : `~/Library/Caches/matrix-terminal-client/avatars`.
- **Aperçus d’images et GIF** : `~/Library/Caches/matrix-terminal-client/previews`, effacés après 30 jours et à la fin de la session.

Pour les appels, indique l’application d’appel Web de ton serveur dans la configuration ; `{room}` est remplacé par l’identifiant du salon :

```toml
[call]
url = "https://element.exemple.org/#/room/{room}"         # Element Web du serveur
# url = "https://call.exemple.org/room/#/?roomId={room}"  # ou Element Call
```

Fichiers et dossiers ne sont lisibles que par toi. Le moteur partagé communique avec les fenêtres par une socket Unix privée, sans aucune écoute réseau.

## Organisation du code

Espace de travail Rust (matrix-rust-sdk, ratatui, ratatui-image) :

| Crate | Rôle |
|---|---|
| `engine` | état : salons, fils, lu/non-lu, brouillons ; ne connaît ni le terminal ni Rex |
| `session` | seul endroit qui parle au serveur Matrix : découverte, connexion OAuth, synchronisation, envois |
| `link` | moteur partagé entre les fenêtres, par socket Unix |
| `config` | fichier de configuration |
| `rex-adapter` | tout ce qui est propre à Rex : onglets, reprise, état, ouverture du navigateur |
| `tui` | interface : assistant, conversation en cartes, écran d’ouverture |
| `polish` | Relire / Réécrire : pont Swift vers le modèle embarqué de macOS (Foundation Models) |

```sh
cargo test                                  # tests
cargo clippy --all-targets -- -D warnings   # lint
```

## Licence

[MIT](LICENSE)
