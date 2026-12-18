# Medição do processo residente

[← Plano do processo leve](../../../docs/plano-processo-leve.md)

Compara dois AppImages em uma sessão GNOME fora da tela, com D-Bus, chaveiro e pasta
pessoal próprios. Nada aparece no desktop real. Exige GNOME Shell, `gnome-keyring`,
PyGObject e uma GPU NVIDIA (`nvidia-smi`).

```bash
npm run package:linux:resident
tools=desktop/scripts/resident-benchmark
work=release/resident-benchmark   # ignorada pelo Git; recebe a cópia dos dados
mkdir -p $work

# Copia banco, uploads e páginas sem os tokens. O perfil de origem só é lido.
python3 $tools/copy_profile.py ~/.config/life-board-app $work/data

# Cerca de 30 minutos por versão; acrescente --fast para um ensaio curto.
$tools/session.sh $work node $PWD/$tools/measure.mjs current <atual.AppImage> $PWD/$work/data $PWD/$work
$tools/session.sh $work node $PWD/$tools/measure.mjs mvp <mvp.AppImage> $PWD/$work/data $PWD/$work

# Checagens funcionais do processo residente (idioma do menu, clique na notificação,
# segundo plano, janela e processo residente encerrados à força), sobre outra cópia.
cp -r $work/data $work/check
$tools/session.sh $work $PWD/$tools/check.sh <mvp.AppImage> $PWD/$work/check
```

Use caminhos absolutos para os AppImages. A pasta de trabalho contém uma cópia dos seus
dados: apague-a quando terminar e nunca a inclua em um commit.
