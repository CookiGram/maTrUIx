# Réglages communs des démonstrations (VHS : https://github.com/charmbracelet/vhs).
# Depuis la racine du dépôt : cargo build && vhs assets/demo/fils.tape
# La maquette fictive (--demo), avec une configuration et un moteur à part.
Set Shell "bash"
Set FontSize 14
Set Width 1300
Set Height 720
Set Padding 10
Set Framerate 12
Set TypingSpeed 60ms
Env MX_CONFIG "/tmp/matruix-demo/config.toml"
Env MX_ENGINE_SOCKET "/tmp/matruix-demo/engine.sock"
Hide
Type "mkdir -p /tmp/matruix-demo && ./target/debug/matruix --demo"
Enter
# Le terminal de VHS ne répond pas aux questions de démarrage (images, clavier) :
# le client attend leur délai avant de s'afficher.
Sleep 12s
Show
