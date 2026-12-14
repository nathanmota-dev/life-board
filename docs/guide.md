# Guia da documentação do Life Board

[← Apresentação e instalação](../README.md)

Os caminhos de arquivos e os comandos desta documentação partem da raiz do
repositório, salvo indicação em contrário.

- [Arquitetura do app](arquitetura.md): estrutura do projeto, processos do Electron,
  comunicação com a interface e comportamento em segundo plano.
- [Frontend](frontend.md): organização das views e componentes, temas, idiomas e
  componentes do shadcn/ui.
- [Backend](backend.md): API em Rust, módulos, banco de dados, migrations e credenciais.
- [Google Agenda](google-agenda.md): criar as credenciais no Google Cloud e conectar
  uma conta em Configurações.
- [Qualidade](qualidade.md): quality gate, performance e relatório único dos PRs.
- [Desenvolvimento](desenvolvimento.md): ambiente local, comandos, build,
  empacotamento e testes.
- [Testes E2E](e2e.md): Playwright com Electron em segundo plano, isolamento,
  cobertura funcional, diagnóstico e CI.
- [Instalação e atualização no Linux](instalacao-linux.md): DEB e AppImage,
  requisitos, migração do AppImage manual e build a partir do código.
- [Instalação e atualização no Windows](instalacao-windows.md): instalador NSIS,
  assinatura, bandeja, notificações, dados e recuperação.
- [Instalação e atualização no macOS](instalacao-macos.md): DMG por processador,
  Gatekeeper, Keychain, itens de login e recuperação.
- [Empacotamento multiplataforma](multiplataforma.md): builds locais e distribuição Linux, nomes dos arquivos
  e feeds de Linux, Windows e macOS, binário do backend, caminhos e validação.
- [Atualizações do aplicativo](atualizacoes.md): cadência, consentimento, DEB/AppImage,
  contrato do feed e testes empacotados.
- [Publicação de releases](releases.md): workflow por tag, arquivos da release,
  teste manual antes de publicar e política de novas execuções.
- [Lançar uma nova versão](nova-versao.md): checklist passo a passo para publicar
  a próxima versão.
- [Validação multiplataforma](validacao-multiplataforma.md): evidências por sistema
  e arquitetura, matriz manual, bloqueios e limitações conhecidas.
- [Plano do processo leve](plano-processo-leve.md): processo residente em Rust para
  reduzir a memória em segundo plano no Linux, com os [resultados do MVP](processo-leve-resultados.md).
