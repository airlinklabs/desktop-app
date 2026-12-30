package dev.airlink.client.screen;

import dev.airlink.client.AirlinkClient;
import dev.airlink.client.BridgeClient;
import net.minecraft.client.gui.GuiGraphics;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.Component;
import net.minecraft.util.FormattedCharSequence;
import org.lwjgl.glfw.GLFW;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Manage one Airlink Minecraft server from inside the game: power, players, console and commands. */
public final class AirlinkServerScreen extends Screen {
	private static final ExecutorService IO = Executors.newFixedThreadPool(1, r -> {
		Thread t = new Thread(r, "airlink-server");
		t.setDaemon(true);
		return t;
	});

	private final AirlinkServersScreen parent;
	private final BridgeClient.Server server;
	private EditBox command;

	private volatile List<String> fetchedLines;
	private volatile boolean linesDone;
	private volatile List<String> fetchedPlayers;
	private volatile String fetchedStatus;
	private volatile boolean playersDone;
	private volatile String fetchedError;
	private volatile String fetchedNote;
	private volatile boolean noticeDone;

	private List<String> lines = List.of();
	private List<String> players = List.of();
	private String status;
	private String error;
	private String note;
	private int ticks;

	public AirlinkServerScreen(AirlinkServersScreen parent, BridgeClient.Server server) {
		super(Component.literal(server.name().isBlank() ? "Airlink server" : server.name()));
		this.parent = parent;
		this.server = server;
		this.status = server.status();
	}

	@Override
	protected void init() {
		int cx = this.width / 2;
		int y = 44;
		int x = cx - 182;
		this.addRenderableWidget(Button.builder(Component.literal("Join"), b -> {
			if (this.minecraft != null) AirlinkClient.join(this.minecraft, this.server.name(), this.server.address());
		}).bounds(x, y, 68, 20).build());
		x += 72;
		this.addRenderableWidget(Button.builder(Component.literal("Start"), b -> this.act("start")).bounds(x, y, 64, 20).build());
		x += 68;
		this.addRenderableWidget(Button.builder(Component.literal("Restart"), b -> this.act("restart")).bounds(x, y, 72, 20).build());
		x += 76;
		this.addRenderableWidget(Button.builder(Component.literal("Stop"), b -> this.act("stop")).bounds(x, y, 64, 20).build());
		x += 68;
		this.addRenderableWidget(Button.builder(Component.literal("Back"), b -> this.onClose()).bounds(x, y, 72, 20).build());

		this.command = new EditBox(this.font, cx - 182, this.height - 38, 280, 20, Component.literal("Command"));
		this.command.setMaxLength(1000);
		this.command.setHint(Component.literal("Say something or run a command"));
		this.addRenderableWidget(this.command);
		this.addRenderableWidget(Button.builder(Component.literal("Send"), b -> this.send()).bounds(cx + 104, this.height - 38, 78, 20).build());
	}

	private void act(String action) {
		this.note = null;
		this.error = null;
		CompletableFuture.runAsync(() -> {
			try {
				BridgeClient.power(this.server.panel(), this.server.id(), action);
				this.fetchedStatus = switch (action) {
					case "start", "restart" -> "starting";
					case "stop" -> "stopping";
					case "kill" -> "offline";
					default -> this.status;
				};
				this.fetchedNote = "Airlink: " + action + " requested.";
			} catch (Exception e) {
				this.fetchedError = message(e);
			} finally {
				this.noticeDone = true;
			}
		}, IO);
	}

	private void send() {
		if (this.command == null) return;
		String text = this.command.getValue().trim();
		if (text.isEmpty()) return;
		this.command.setValue("");
		this.note = null;
		this.error = null;
		CompletableFuture.runAsync(() -> {
			try {
				BridgeClient.command(this.server.panel(), this.server.id(), text);
				this.fetchedNote = "Command sent.";
			} catch (Exception e) {
				this.fetchedError = message(e);
			} finally {
				this.noticeDone = true;
			}
		}, IO);
	}

	private void pollConsole() {
		CompletableFuture.runAsync(() -> {
			try {
				List<String> out = new ArrayList<>();
				for (BridgeClient.ConsoleLine l : BridgeClient.console(this.server.panel(), this.server.id(), 200)) out.add(l.text());
				this.fetchedLines = List.copyOf(out);
			} catch (Exception e) {
				this.fetchedError = message(e);
			} finally {
				this.linesDone = true;
			}
		}, IO);
	}

	private void pollPlayers() {
		CompletableFuture.runAsync(() -> {
			try {
				for (BridgeClient.Server s : BridgeClient.servers()) {
					if (!s.id().equals(this.server.id())) continue;
					this.fetchedPlayers = s.playerNames();
					this.fetchedStatus = s.status();
					break;
				}
			} catch (Exception e) {
				// The console poll already shows the connection error.
			} finally {
				this.playersDone = true;
			}
		}, IO);
	}

	private static String message(Exception e) {
		return e.getMessage() == null || e.getMessage().isBlank() ? "The Airlink desktop app is not reachable." : e.getMessage();
	}

	@Override
	public void tick() {
		if (this.ticks++ % 40 == 0) this.pollConsole();
		if (this.ticks % 100 == 0) this.pollPlayers();
		if (this.linesDone) {
			this.linesDone = false;
			if (this.fetchedLines != null) this.lines = this.fetchedLines;
		}
		if (this.playersDone) {
			this.playersDone = false;
			if (this.fetchedPlayers != null) this.players = this.fetchedPlayers;
			if (this.fetchedStatus != null) this.status = this.fetchedStatus;
		}
		if (this.noticeDone) {
			this.noticeDone = false;
			this.error = this.fetchedError;
			this.note = this.fetchedNote;
			this.fetchedError = null;
			this.fetchedNote = null;
			if (this.fetchedStatus != null) {
				this.status = this.fetchedStatus;
				this.fetchedStatus = null;
			}
			this.pollConsole();
		}
	}

	private static String clean(String text) {
		if (text == null) return "";
		String s = text.replaceAll("\u001B\\[[0-9;?]*[ -/]*[@-~]", "");
		s = s.replaceAll("§.", "");
		return s.stripTrailing();
	}

	private static int statusColor(String s) {
		String v = s == null ? "" : s.toLowerCase(Locale.ROOT);
		if (v.equals("running")) return 0x55FF55;
		if (v.equals("starting") || v.equals("stopping") || v.equals("installing")) return 0xFFAA00;
		if (v.equals("offline")) return 0xAAAAAA;
		return 0xFF8080;
	}

	@Override
	public void render(GuiGraphics g, int mouseX, int mouseY, float partialTick) {
		super.render(g, mouseX, mouseY, partialTick);
		int cx = this.width / 2;
		g.drawCenteredString(this.font, this.title, cx, 9, 0xFFFFFF);
		String info = this.server.address() + " · " + this.status + " · " + AirlinkClient.softwareLabel(this.server)
			+ (this.server.version().isBlank() ? "" : " " + this.server.version());
		g.drawCenteredString(this.font, Component.literal(info), cx, 24, statusColor(this.status));

		int left = cx - 210;
		int top = 72;
		int boxW = 420;
		int boxH = this.height - top - 78;
		g.fill(left - 1, top - 1, left + boxW + 1, top + boxH + 1, 0xFF3A3A3A);
		g.fill(left, top, left + boxW, top + boxH, 0xFF0E0E12);
		int maxLines = Math.max(1, (boxH - 8) / 10);
		List<FormattedCharSequence> shown = new ArrayList<>();
		int from = Math.max(0, this.lines.size() - 80);
		for (int i = from; i < this.lines.size(); i++) {
			String line = clean(this.lines.get(i));
			if (line.isEmpty()) continue;
			shown.addAll(this.font.split(Component.literal(line), boxW - 12));
		}
		if (shown.isEmpty()) {
			g.drawCenteredString(this.font, Component.literal("No console output yet."), cx, top + boxH / 2 - 4, 0x808080);
		} else {
			int start = Math.max(0, shown.size() - maxLines);
			int y = top + 5;
			for (int i = start; i < shown.size(); i++) {
				g.drawString(this.font, shown.get(i), left + 6, y, 0xD0D0D0);
				y += 10;
			}
		}

		String playerLine;
		if (!this.players.isEmpty()) playerLine = "Players (" + this.players.size() + "): " + String.join(", ", this.players);
		else if (this.server.players() > 0) playerLine = "Players: " + this.server.players() + " online";
		else playerLine = "Players: nobody online";
		if (playerLine.length() > 80) playerLine = playerLine.substring(0, 79) + "…";
		g.drawCenteredString(this.font, Component.literal(playerLine), cx, this.height - 57, 0xD0D0D0);

		String line = this.error != null ? this.error : this.note;
		if (line != null && !line.isBlank()) {
			if (line.length() > 90) line = line.substring(0, 89) + "…";
			g.drawCenteredString(this.font, Component.literal(line), cx, this.height - 70, this.error != null ? 0xFF8080 : 0x55FF55);
		}
	}

	@Override
	public boolean keyPressed(int keyCode, int scanCode, int modifiers) {
		if (keyCode == GLFW.GLFW_KEY_ENTER && this.command != null && this.command.isFocused()) {
			this.send();
			return true;
		}
		return super.keyPressed(keyCode, scanCode, modifiers);
	}

	@Override
	public void onClose() {
		if (this.minecraft != null) this.minecraft.setScreen(this.parent);
	}
}
