package dev.airlink.client;

import dev.airlink.client.mixin.JoinMultiplayerScreenAccessor;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.gui.screens.multiplayer.JoinMultiplayerScreen;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.ServerList;
import net.minecraft.client.multiplayer.resolver.ServerAddress;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Entry point of the client mod.
 *
 * The mod only reads. Servers and join requests come from the local bridge of the Airlink desktop app,
 * which holds the panel login. The server list injects the Airlink servers while the multiplayer screen is
 * open and removes them again before the screen saves its list.
 */
public final class AirlinkClient implements ClientModInitializer {
	public static final String MOD_ID = "airlink";
	private static final ExecutorService IO = Executors.newFixedThreadPool(2, r -> {
		Thread t = new Thread(r, "airlink-bridge");
		t.setDaemon(true);
		return t;
	});

	private static volatile List<BridgeClient.Server> servers = List.of();
	private static volatile int version = 0;
	private static int injectedVersion = -1;
	private static final List<ServerData> injected = new ArrayList<>();
	private static volatile BridgeClient.Join pendingJoin;
	private static volatile String lastError;
	private static volatile String lastListError;
	private static final AtomicBoolean refreshing = new AtomicBoolean();
	private static final AtomicBoolean checkingJoin = new AtomicBoolean();
	private static int ticks;

	@Override
	public void onInitializeClient() {
		ClientTickEvents.END_CLIENT_TICK.register(AirlinkClient::tick);
	}

	public static List<BridgeClient.Server> servers() {
		return servers;
	}

	public static String lastError() {
		return lastError == null ? lastListError : lastError;
	}

	/** Called at the start of {@code JoinMultiplayerScreen.init()}, before the list is drawn and pinged. */
	public static void inject(ServerList list) {
		remove(list);
		for (BridgeClient.Server s : servers) {
			if (!validAddress(s.address())) continue;
			ServerData d = new ServerData(s.name().isBlank() ? "Airlink server" : s.name() + " §7[Airlink]", s.address(), ServerData.Type.OTHER);
			list.add(d, false);
			injected.add(d);
		}
		injectedVersion = version;
	}

	/** Called before the multiplayer screen saves its list, so Airlink servers never land in servers.dat. */
	public static void remove(ServerList list) {
		for (ServerData d : injected) list.remove(d);
		injected.clear();
	}

	/** The screen was opened again with the same list, for example after a refresh in the server list. */
	public static boolean needsRefresh() {
		return injectedVersion != version;
	}

	private static boolean validAddress(String address) {
		if (address == null || address.isBlank()) return false;
		try {
			ServerAddress a = ServerAddress.parseString(address);
			return a.getPort() > 0 && a.getPort() <= 65535;
		} catch (Exception e) {
			return false;
		}
	}

	public static void join(Minecraft mc, String name, String address) {
		if (!validAddress(address) || mc.screen == null) return;
		try {
			ServerData data = new ServerData(name == null || name.isBlank() ? "Airlink server" : name, address, ServerData.Type.OTHER);
			ConnectScreen.startConnecting(mc.screen, mc, ServerAddress.parseString(address), data, false, null);
		} catch (Exception e) {
			lastError = "Could not connect to " + address + ": " + e.getMessage();
		}
	}

	private static boolean canAutoJoin(Minecraft mc) {
		return mc.screen instanceof TitleScreen || mc.screen instanceof JoinMultiplayerScreen;
	}

	private static void refreshServers() {
		if (!refreshing.compareAndSet(false, true)) return;
		CompletableFuture.runAsync(() -> {
			try {
				List<BridgeClient.Server> next = BridgeClient.servers();
				if (!next.equals(servers)) {
					servers = next;
					version++;
				}
				lastListError = null;
				lastError = null;
			} catch (Exception e) {
				lastListError = e.getMessage() == null ? "The Airlink desktop app is not reachable." : e.getMessage();
			} finally {
				refreshing.set(false);
			}
		}, IO);
	}

	private static void pollJoin() {
		if (!checkingJoin.compareAndSet(false, true)) return;
		CompletableFuture.runAsync(() -> {
			try {
				BridgeClient.Join j = BridgeClient.takeJoin();
				if (j != null) pendingJoin = j;
				lastError = null;
			} catch (Exception e) {
				lastListError = e.getMessage() == null ? "The Airlink desktop app is not reachable." : e.getMessage();
			} finally {
				checkingJoin.set(false);
			}
		}, IO);
	}

	private static void tick(Minecraft mc) {
		ticks++;
		if (ticks % 20 == 0) refreshServers();
		if (mc.screen == null) return;
		// New servers arrived from the bridge while the multiplayer list is open: build the list again with them.
		if (mc.screen instanceof JoinMultiplayerScreen js && needsRefresh()) {
			mc.setScreen(new JoinMultiplayerScreen(((JoinMultiplayerScreenAccessor) js).airlink$getLastScreen()));
			return;
		}
		BridgeClient.Join j = pendingJoin;
		if (j != null && canAutoJoin(mc)) {
			pendingJoin = null;
			join(mc, j.name(), j.address());
			return;
		}
		if (ticks % 10 == 0 && canAutoJoin(mc) && pendingJoin == null) pollJoin();
	}

	public static void refreshNow() {
		refreshServers();
	}

	/** Lowercase software name, or "minecraft" when the panel could not tell. */
	public static String softwareLabel(BridgeClient.Server s) {
		String software = s.software() == null ? "" : s.software().trim().toLowerCase(Locale.ROOT);
		return software.isEmpty() ? "Minecraft" : software;
	}
}
